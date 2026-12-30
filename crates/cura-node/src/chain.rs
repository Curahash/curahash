//! In-memory chain + state, fork choice by cumulative work. Identical logic on every peer.

use std::collections::VecDeque;
use std::path::Path;

use anyhow::{anyhow, Result};
use cura_core::{
    block_reward_mol, compute_merkle_root, genesis_block, next_difficulty, Block, BlockHeader,
    ChainState, PayoutOutput, Transaction, LWMA_WINDOW, MAINNET_CHAIN_ID, MIN_TX_FEE_MOL,
    TESTNET_CHAIN_ID,
};
use cura_pouw::MolecularCandidate;

use crate::storage::Storage;

pub const MIN_DIFFICULTY_MAINNET: u64 = 2048;
pub const MIN_DIFFICULTY_TESTNET: u64 = 64;
pub const MAX_MEMPOOL_TXS: usize = 5000;
pub const MAX_REORG_DEPTH: u64 = 100;

pub struct Chain {
    pub blocks: Vec<Block>,
    pub state: ChainState,
    pub storage: Storage,
    pub testnet: bool,
    pub mempool: Vec<Transaction>,
    pub discoveries: VecDeque<MolecularCandidate>,
}

impl Chain {
    pub fn open(datadir: &Path, testnet: bool) -> Result<Self> {
        let storage = Storage::open(datadir)?;
        let expected_genesis = genesis_block(testnet);
        let chain_id = if testnet { TESTNET_CHAIN_ID } else { MAINNET_CHAIN_ID };
        let mut init_state = ChainState::new_genesis();
        init_state.chain_id = chain_id;
        let mut chain = Self {
            blocks: vec![expected_genesis.clone()],
            state: init_state,
            storage,
            testnet,
            mempool: Vec::new(),
            discoveries: VecDeque::new(),
        };
        let stored = chain.storage.load_blocks()?;
        if stored.is_empty() {
            chain.storage.append_block(&chain.blocks[0].clone())?;
        } else {
            if stored[0].header.block_hash() != expected_genesis.header.block_hash() {
                return Err(anyhow!("stored genesis hash does not match current network/version"));
            }
            let mut rebuilt = vec![stored[0].clone()];
            let mut state = ChainState::new_genesis();
            state.chain_id = chain_id;
            let mut discoveries = VecDeque::new();
            let mut truncated = false;
            for b in stored.iter().skip(1) {
                let prev = rebuilt.last().unwrap().header.clone();
                let diff = Self::expected_difficulty_for(&rebuilt, chain.min_difficulty());
                match state.apply_block(b, &prev, diff) {
                    Ok(cand) => {
                        rebuilt.push(b.clone());
                        discoveries.push_back(cand);
                        while discoveries.len() > 500 {
                            discoveries.pop_front();
                        }
                    }
                    Err(e) => {
                        tracing::warn!("stopping chain rebuild at height {}: {e} — repairing on disk", b.header.height);
                        truncated = true;
                        break;
                    }
                }
            }
            if truncated {
                chain.storage.rewrite_chain(&rebuilt)?;
            }
            chain.blocks = rebuilt;
            chain.state = state;
            chain.discoveries = discoveries;
        }
        Ok(chain)
    }

    pub fn min_difficulty(&self) -> u64 {
        if self.testnet {
            MIN_DIFFICULTY_TESTNET
        } else {
            MIN_DIFFICULTY_MAINNET
        }
    }

    pub fn tip(&self) -> &BlockHeader {
        &self.blocks.last().unwrap().header
    }

    pub fn height(&self) -> u64 {
        self.tip().height
    }

    pub fn cumulative_work(&self) -> u128 {
        self.blocks.iter().map(|b| b.header.difficulty as u128).sum()
    }

    fn expected_difficulty_for(blocks: &[Block], min_diff: u64) -> u64 {
        let start = blocks.len().saturating_sub(LWMA_WINDOW);
        let headers: Vec<BlockHeader> = blocks[start..].iter().map(|b| b.header.clone()).collect();
        next_difficulty(&headers, min_diff)
    }

    pub fn next_difficulty(&self) -> u64 {
        Self::expected_difficulty_for(&self.blocks, self.min_difficulty())
    }

    /// Funds received in the last `MIN_SPEND_CONFIRMATIONS - 1` blocks (< 6 confirmations)
    /// that cannot be spent yet (standard 6-confirmation PoW maturity).
    pub fn immature_balance_of(&self, address: &str) -> u64 {
        let lock_blocks = cura_core::MIN_SPEND_CONFIRMATIONS.saturating_sub(1) as usize;
        let mut immature: u64 = 0;
        for b in self.blocks.iter().rev().take(lock_blocks) {
            for p in &b.coinbase_payouts {
                if p.address == address {
                    immature = immature.saturating_add(p.amount_mol);
                }
            }
            for tx in &b.transactions {
                if let cura_core::TxPayload::Transfer { to, amount_mol } = &tx.payload {
                    if to == address {
                        immature = immature.saturating_add(*amount_mol);
                    }
                }
            }
        }
        immature.min(self.state.balance_of(address))
    }

    /// Confirmed spendable balance with at least `MIN_SPEND_CONFIRMATIONS` (6) confirmations.
    pub fn spendable_balance_of(&self, address: &str) -> u64 {
        self.state
            .balance_of(address)
            .saturating_sub(self.immature_balance_of(address))
    }

    pub fn add_tx(&mut self, tx: Transaction) -> Result<(String, bool)> {
        tx.verify_signature()?;
        if tx.fee_mol < MIN_TX_FEE_MOL {
            return Err(anyhow!("fee below minimum {MIN_TX_FEE_MOL} mol"));
        }
        let txid = tx.txid_hex();
        if self.mempool.iter().any(|t| t.txid_hex() == txid) {
            return Ok((txid, false));
        }
        if self.mempool.len() >= MAX_MEMPOOL_TXS {
            return Err(anyhow!("mempool full"));
        }
        if self.mempool.iter().any(|t| t.from == tx.from && t.nonce == tx.nonce) {
            return Err(anyhow!("conflicting transaction with same sender and nonce already in mempool"));
        }
        // Standard PoW 6-confirmation maturity check before accepting into mempool.
        let required_spend_mol = match &tx.payload {
            cura_core::TxPayload::Transfer { amount_mol, .. } => amount_mol.saturating_add(tx.fee_mol),
            cura_core::TxPayload::SubmitCampaign { deposit_mol, .. } => deposit_mol.saturating_add(tx.fee_mol),
            cura_core::TxPayload::VoteCampaign { .. } => tx.fee_mol,
        };
        let spendable_mol = self.spendable_balance_of(&tx.from);
        if required_spend_mol > spendable_mol {
            let imm = self.immature_balance_of(&tx.from);
            return Err(anyhow!(
                "insufficient confirmed balance: need {} (spendable with >= {} confirmations: {}, pending < {} conf: {})",
                cura_core::format_cura(required_spend_mol),
                cura_core::MIN_SPEND_CONFIRMATIONS,
                cura_core::format_cura(spendable_mol),
                cura_core::MIN_SPEND_CONFIRMATIONS,
                cura_core::format_cura(imm)
            ));
        }
        // Dry-run against current state so we never gossip invalid transactions.
        let mut probe = self.state.clone();
        probe.apply_tx(&tx)?;
        self.mempool.push(tx);
        Ok((txid, true))
    }

    /// Assemble a mining template at the current tip.
    pub fn build_template(
        &self,
        miner_address: &str,
        payouts: Vec<PayoutOutput>,
        timestamp: u64,
    ) -> (BlockHeader, Vec<Transaction>, Vec<PayoutOutput>, String) {
        let difficulty = self.next_difficulty();
        let height = self.height() + 1;
        let target = self.state.active_target_owned(height);
        let target_id = target.target_id.clone();

        let mut txs = Vec::new();
        let mut probe = self.state.clone();
        let mut fees = 0u64;
        for tx in self.mempool.iter().take(500) {
            if let Ok(f) = probe.apply_tx(tx) {
                fees += f;
                txs.push(tx.clone());
            }
        }

        let subsidy = block_reward_mol(height);
        let total = subsidy + fees;
        let payouts = if payouts.is_empty() {
            vec![PayoutOutput {
                address: miner_address.to_string(),
                amount_mol: total,
            }]
        } else {
            // PPLNS mode: scale provided share-weights to the total reward.
            let weight_sum: u128 = payouts.iter().map(|p| p.amount_mol as u128).sum();
            if weight_sum == 0 {
                vec![PayoutOutput {
                    address: miner_address.to_string(),
                    amount_mol: total,
                }]
            } else {
                let mut out: Vec<PayoutOutput> = payouts
                    .iter()
                    .map(|p| PayoutOutput {
                        address: p.address.clone(),
                        amount_mol: ((total as u128 * p.amount_mol as u128) / weight_sum) as u64,
                    })
                    .filter(|p| p.amount_mol > 0)
                    .collect();
                if out.is_empty() {
                    out.push(PayoutOutput {
                        address: miner_address.to_string(),
                        amount_mol: total,
                    });
                }
                out
            }
        };

        let merkle_root = compute_merkle_root(&payouts, &txs);
        let header = BlockHeader {
            version: 1,
            height,
            prev_hash: self.tip().block_hash(),
            merkle_root,
            timestamp: timestamp.max(self.tip().timestamp),
            difficulty,
            target_id: target_id.clone(),
            miner_address: miner_address.to_string(),
            nonce: 0,
            affinity_mkcal: 0,
            ligand_hash: [0u8; 32],
        };
        (header, txs, payouts, target_id)
    }

    /// Validate and connect a block at the tip.
    pub fn accept_block(&mut self, block: Block) -> Result<MolecularCandidate> {
        let prev = self.tip().clone();
        let diff = self.next_difficulty();
        let mut next_state = self.state.clone();
        let cand = next_state.apply_block(&block, &prev, diff)?;
        // Persist BEFORE mutating in-memory state for crash atomicity.
        self.storage.append_block(&block)?;
        self.state = next_state;
        self.blocks.push(block);
        // Purge included or now-invalidated transactions from mempool.
        let mut kept = Vec::with_capacity(self.mempool.len());
        let mut probe = self.state.clone();
        for tx in self.mempool.drain(..) {
            if probe.apply_tx(&tx).is_ok() {
                kept.push(tx);
            }
        }
        self.mempool = kept;
        self.discoveries.push_back(cand.clone());
        while self.discoveries.len() > 500 {
            self.discoveries.pop_front();
        }
        Ok(cand)
    }

    /// Replace the local chain with a heavier valid chain received from a peer (reorg).
    pub fn try_reorg(&mut self, candidate_blocks: Vec<Block>) -> Result<bool> {
        if candidate_blocks.is_empty() {
            return Ok(false);
        }
        if candidate_blocks[0].header.block_hash() != self.blocks[0].header.block_hash() {
            return Err(anyhow!("genesis mismatch: different network"));
        }
        // Anti-long-range-51% protection: compute common ancestor and reject reorgs deeper than MAX_REORG_DEPTH
        let mut common_height: u64 = 0;
        let max_cmp = self.blocks.len().min(candidate_blocks.len());
        for i in 0..max_cmp {
            if self.blocks[i].header.block_hash() == candidate_blocks[i].header.block_hash() {
                common_height = self.blocks[i].header.height;
            } else {
                break;
            }
        }
        let reorg_depth = self.height().saturating_sub(common_height);
        if self.height() > MAX_REORG_DEPTH && reorg_depth > MAX_REORG_DEPTH {
            return Err(anyhow!(
                "reorg rejected: depth {reorg_depth} exceeds MAX_REORG_DEPTH ({MAX_REORG_DEPTH})"
            ));
        }
        let mut state = ChainState::new_genesis();
        state.chain_id = if self.testnet { TESTNET_CHAIN_ID } else { MAINNET_CHAIN_ID };
        let mut accepted = vec![candidate_blocks[0].clone()];
        let mut discoveries = VecDeque::new();
        for b in candidate_blocks.iter().skip(1) {
            let prev = accepted.last().unwrap().header.clone();
            let diff = Self::expected_difficulty_for(&accepted, self.min_difficulty());
            let cand = state.apply_block(b, &prev, diff)?;
            accepted.push(b.clone());
            discoveries.push_back(cand);
            while discoveries.len() > 500 {
                discoveries.pop_front();
            }
        }
        let new_work: u128 = accepted.iter().map(|b| b.header.difficulty as u128).sum();
        if new_work <= self.cumulative_work() {
            return Ok(false);
        }
        self.storage.rewrite_chain(&accepted)?;
        self.blocks = accepted;
        self.state = state;
        self.discoveries = discoveries;
        Ok(true)
    }
}
