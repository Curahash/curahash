//! Core consensus types, tokenomics, address encoding, and state machine for CuraHash (CURA).

use std::collections::BTreeMap;

use bech32::{Bech32m, Hrp};
use cura_pouw::{
    build_target, difficulty_to_target, evaluate_candidate_at_height, genesis_targets, hash_meets_target, all_holo_targets, season_targets_for_height, v3_holo_targets, SEASON_ROTATION_HEIGHT, V3_ACTIVATION_HEIGHT,
    MolecularCandidate, ProteinTarget,
};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod chainparams;
pub mod consensus;
pub mod genesis;

pub use chainparams::*;
pub use consensus::*;
pub use genesis::*;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid address: {0}")]
    InvalidAddress(String),
    #[error("invalid signature")]
    InvalidSignature,
    #[error("invalid nonce: expected {expected}, got {got}")]
    InvalidNonce { expected: u64, got: u64 },
    #[error("insufficient balance: need {need} mol, have {have} mol")]
    InsufficientBalance { need: u64, have: u64 },
    #[error("fee too low: minimum is {0} mol")]
    FeeTooLow(u64),
    #[error("campaign deposit too low: minimum is {0} mol")]
    CampaignDepositTooLow(u64),
    #[error("campaign already exists: {0}")]
    CampaignExists(String),
    #[error("unknown target/campaign: {0}")]
    UnknownTarget(String),
    #[error("invalid block: {0}")]
    InvalidBlock(String),
    #[error("arithmetic overflow")]
    Overflow,
}

/// Derive a `cura1...` Bech32m address from a 32-byte Ed25519 public key.
/// Encodes the 20-byte BLAKE3 hash of the public key (compact & quantum-resistant-hash-bound).
pub fn pubkey_to_address(pubkey: &[u8; 32]) -> String {
    let h = blake3::hash(pubkey);
    let payload = &h.as_bytes()[..20];
    let hrp = Hrp::parse(ADDRESS_HRP).expect("valid hrp");
    bech32::encode::<Bech32m>(hrp, payload).expect("valid bech32m")
}

/// Validate a canonical lowercase `cura1...` Bech32m address and return its 20-byte payload.
pub fn validate_address(addr: &str) -> Result<[u8; 20], CoreError> {
    if addr != addr.to_ascii_lowercase() {
        return Err(CoreError::InvalidAddress(
            "address must be canonical lowercase bech32m".into(),
        ));
    }
    let (hrp, data) = bech32::decode(addr).map_err(|e| CoreError::InvalidAddress(e.to_string()))?;
    if hrp.as_str() != ADDRESS_HRP {
        return Err(CoreError::InvalidAddress(format!(
            "expected prefix '{ADDRESS_HRP}', got '{}'",
            hrp.as_str()
        )));
    }
    if data.len() != 20 {
        return Err(CoreError::InvalidAddress(format!(
            "expected 20-byte payload, got {}",
            data.len()
        )));
    }
    // Re-encode with Bech32m to strictly reject legacy Bech32 checksums.
    let canonical = bech32::encode::<Bech32m>(hrp, &data)
        .map_err(|e| CoreError::InvalidAddress(e.to_string()))?;
    if canonical != addr {
        return Err(CoreError::InvalidAddress("address must use Bech32m checksum".into()));
    }
    let mut out = [0u8; 20];
    out.copy_from_slice(&data);
    Ok(out)
}

/// Format base units (`mol`) into human-readable `CURA` string.
pub fn format_cura(mol: u64) -> String {
    let whole = mol / MOL_PER_CURA;
    let frac = mol % MOL_PER_CURA;
    format!("{whole}.{frac:08} CURA")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TxPayload {
    /// Standard CURA transfer.
    Transfer { to: String, amount_mol: u64 },
    /// On-chain scientific research campaign bounty: 50% burned + 50% bonus pool for miners!
    SubmitCampaign {
        target_id: String,
        name: String,
        disease: String,
        pdb_reference: String,
        pocket_seed_hex: String,
        min_affinity_mkcal: i32,
        deposit_mol: u64,
    },
    /// On-chain scientific governance vote to prioritize a disease target.
    VoteCampaign { target_id: String, weight_mol: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    #[serde(default = "default_chain_id")]
    pub chain_id: u32,
    pub from: String,
    pub pubkey_hex: String,
    pub nonce: u64,
    pub fee_mol: u64,
    pub payload: TxPayload,
    pub signature_hex: String,
}

fn default_chain_id() -> u32 { MAINNET_CHAIN_ID }

impl Transaction {
    /// Canonical signing bytes (everything except `signature_hex`).
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut h = blake3::Hasher::new();
        h.update(b"CURAHASH_TX_V2");
        h.update(&self.chain_id.to_le_bytes());
        h.update(self.from.as_bytes());
        h.update(self.pubkey_hex.as_bytes());
        h.update(&self.nonce.to_le_bytes());
        h.update(&self.fee_mol.to_le_bytes());
        let payload_json = serde_json::to_vec(&self.payload).expect("serialize tx payload");
        h.update(&payload_json);
        h.finalize().as_bytes().to_vec()
    }

    pub fn txid(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        h.update(b"CURAHASH_TXID_V1");
        h.update(&self.signing_bytes());
        h.update(self.signature_hex.as_bytes());
        *h.finalize().as_bytes()
    }

    pub fn txid_hex(&self) -> String {
        hex::encode(self.txid())
    }

    pub fn verify_signature(&self) -> Result<(), CoreError> {
        validate_address(&self.from)?;
        let pk_bytes = hex::decode(&self.pubkey_hex).map_err(|_| CoreError::InvalidSignature)?;
        if pk_bytes.len() != 32 {
            return Err(CoreError::InvalidSignature);
        }
        let mut pk_arr = [0u8; 32];
        pk_arr.copy_from_slice(&pk_bytes);
        if pubkey_to_address(&pk_arr) != self.from {
            return Err(CoreError::InvalidSignature);
        }
        let sig_bytes = hex::decode(&self.signature_hex).map_err(|_| CoreError::InvalidSignature)?;
        if sig_bytes.len() != 64 {
            return Err(CoreError::InvalidSignature);
        }
        let vk = VerifyingKey::from_bytes(&pk_arr).map_err(|_| CoreError::InvalidSignature)?;
        let sig = Signature::from_slice(&sig_bytes).map_err(|_| CoreError::InvalidSignature)?;
        vk.verify_strict(&self.signing_bytes(), &sig)
            .map_err(|_| CoreError::InvalidSignature)
    }
}

/// Optional PPLNS payout split embedded in coinbase when a node runs in built-in PPLNS pool mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayoutOutput {
    pub address: String,
    pub amount_mol: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockHeader {
    pub version: u32,
    pub height: u64,
    pub prev_hash: [u8; 32],
    pub merkle_root: [u8; 32],
    pub timestamp: u64,
    pub difficulty: u64,
    pub target_id: String,
    pub miner_address: String,
    pub nonce: u64,
    /// Best binding affinity found by the winning nonce (milli-kcal/mol).
    pub affinity_mkcal: i32,
    /// Ligand encoding hash committed in the header.
    pub ligand_hash: [u8; 32],
}

impl BlockHeader {
    /// Header bytes hashed before `(target_id, nonce)` inside `MolHash-V1`.
    pub fn pow_prefix(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(128);
        buf.extend_from_slice(&self.version.to_le_bytes());
        buf.extend_from_slice(&self.height.to_le_bytes());
        buf.extend_from_slice(&self.prev_hash);
        buf.extend_from_slice(&self.merkle_root);
        buf.extend_from_slice(&self.timestamp.to_le_bytes());
        buf.extend_from_slice(&self.difficulty.to_le_bytes());
        buf.extend_from_slice(self.miner_address.as_bytes());
        buf
    }

    pub fn block_hash(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        h.update(b"CURAHASH_PROOF_V1");
        h.update(&self.pow_prefix());
        h.update(self.target_id.as_bytes());
        h.update(&self.nonce.to_le_bytes());
        h.update(&self.ligand_hash);
        h.update(&self.affinity_mkcal.to_le_bytes());
        *h.finalize().as_bytes()
    }

    pub fn block_hash_hex(&self) -> String {
        hex::encode(self.block_hash())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub header: BlockHeader,
    /// Coinbase payout distribution (single output in Solo mode, or multi-output in built-in PPLNS mode).
    pub coinbase_payouts: Vec<PayoutOutput>,
    pub transactions: Vec<Transaction>,
    /// Open-source molecular discovery metadata published with this block.
    pub candidate: Option<MolecularCandidate>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountState {
    pub balance_mol: u64,
    pub nonce: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignState {
    pub target: ProteinTarget,
    pub sponsor: String,
    pub bonus_pool_mol: u64,
    pub burned_mol: u64,
    pub votes_mol: u64,
    pub candidates_found: u64,
    pub best_affinity_mkcal: i32,
    pub best_formula: String,
}

/// Full deterministic ledger state rebuilt/maintained by every equal peer node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainState {
    #[serde(default = "default_chain_id")]
    pub chain_id: u32,
    pub accounts: BTreeMap<String, AccountState>,
    pub campaigns: BTreeMap<String, CampaignState>,
    pub total_minted_mol: u64,
    pub total_burned_mol: u64,
    pub cumulative_work: u128,
}

impl ChainState {
    pub fn new_genesis() -> Self {
        let mut campaigns = BTreeMap::new();
        for t in genesis_targets() {
            campaigns.insert(
                t.target_id.clone(),
                CampaignState {
                    target: t,
                    sponsor: "genesis-open-science".to_string(),
                    bonus_pool_mol: 0,
                    burned_mol: 0,
                    votes_mol: 0,
                    candidates_found: 0,
                    best_affinity_mkcal: 0,
                    best_formula: String::new(),
                },
            );
        }
        Self {
            chain_id: MAINNET_CHAIN_ID,
            accounts: BTreeMap::new(),
            campaigns,
            total_minted_mol: 0,
            total_burned_mol: 0,
            cumulative_work: 0,
        }
    }

    pub fn balance_of(&self, addr: &str) -> u64 {
        self.accounts.get(addr).map(|a| a.balance_mol).unwrap_or(0)
    }

    pub fn nonce_of(&self, addr: &str) -> u64 {
        self.accounts.get(addr).map(|a| a.nonce).unwrap_or(0)
    }

    /// Select the highest-priority active scientific campaign for a given height.
    /// Rotates among campaigns weighted by votes + bonus pool so all targets get screened.
    pub fn active_target_for_height(&self, height: u64) -> &ProteinTarget {
        let mut list: Vec<&CampaignState> = self.campaigns.values().collect();
        list.sort_by(|a, b| {
            let score_a = a.votes_mol.saturating_add(a.bonus_pool_mol);
            let score_b = b.votes_mol.saturating_add(b.bonus_pool_mol);
            score_b
                .cmp(&score_a)
                .then_with(|| a.target.target_id.cmp(&b.target.target_id))
        });
        let idx = (height as usize) % list.len();
        &list[idx].target
    }

    /// Resolve a target by `target_id` at a given block height:
    /// uses the 10 validated HOLO targets for height >= V3_ACTIVATION_HEIGHT.
    pub fn target_for_height(&self, target_id: &str, height: u64) -> Option<ProteinTarget> {
        if height >= SEASON_ROTATION_HEIGHT {
            if let Some(t) = all_holo_targets().into_iter().find(|t| t.target_id == target_id) {
                return Some(t);
            }
        } else if height >= V3_ACTIVATION_HEIGHT {
            if let Some(t) = v3_holo_targets().into_iter().find(|t| t.target_id == target_id) {
                return Some(t);
            }
        }
        self.campaigns.get(target_id).map(|c| c.target.clone())
    }

    /// Height-aware owned target selection for mining templates (automatic disease season rotation).
    /// After `SEASON_ROTATION_HEIGHT`, funded or voted on-chain campaigns are included alongside
    /// the current season's HOLO targets, and whenever any active target carries stake
    /// (`votes_mol + bonus_pool_mol > 0`), the pool is deterministically ordered by stake
    /// descending (tie-broken by `target_id`). With zero stake, the built-in season order is
    /// preserved unchanged.
    pub fn active_target_owned(&self, height: u64) -> ProteinTarget {
        if height >= SEASON_ROTATION_HEIGHT {
            let mut pool = season_targets_for_height(height);
            for cs in self.campaigns.values() {
                if (cs.bonus_pool_mol > 0 || cs.votes_mol > 0)
                    && !pool.iter().any(|t| t.target_id == cs.target.target_id)
                {
                    pool.push(cs.target.clone());
                }
            }
            if !pool.is_empty() {
                let any_staked = pool.iter().any(|t| {
                    self.campaigns
                        .get(&t.target_id)
                        .map(|c| c.votes_mol > 0 || c.bonus_pool_mol > 0)
                        .unwrap_or(false)
                });
                if any_staked {
                    pool.sort_by(|a, b| {
                        let score_a = self
                            .campaigns
                            .get(&a.target_id)
                            .map(|c| c.votes_mol.saturating_add(c.bonus_pool_mol))
                            .unwrap_or(0);
                        let score_b = self
                            .campaigns
                            .get(&b.target_id)
                            .map(|c| c.votes_mol.saturating_add(c.bonus_pool_mol))
                            .unwrap_or(0);
                        score_b
                            .cmp(&score_a)
                            .then_with(|| a.target_id.cmp(&b.target_id))
                    });
                }
                return pool[(height as usize) % pool.len()].clone();
            }
        }
        let base = self.active_target_for_height(height);
        self.target_for_height(&base.target_id, height).unwrap_or_else(|| base.clone())
    }

    /// Validate and apply a single transaction to a mutable state clone.
    pub fn apply_tx(&mut self, tx: &Transaction) -> Result<u64, CoreError> {
        if tx.chain_id != self.chain_id {
            return Err(CoreError::InvalidBlock(format!("wrong chain_id: expected {}, got {}", self.chain_id, tx.chain_id)));
        }
        tx.verify_signature()?;
        if tx.fee_mol < MIN_TX_FEE_MOL {
            return Err(CoreError::FeeTooLow(MIN_TX_FEE_MOL));
        }

        let sender_acct = self.accounts.entry(tx.from.clone()).or_default();
        if tx.nonce != sender_acct.nonce {
            return Err(CoreError::InvalidNonce {
                expected: sender_acct.nonce,
                got: tx.nonce,
            });
        }

        match &tx.payload {
            TxPayload::Transfer { to, amount_mol } => {
                validate_address(to)?;
                let total = amount_mol.checked_add(tx.fee_mol).ok_or(CoreError::Overflow)?;
                if sender_acct.balance_mol < total {
                    return Err(CoreError::InsufficientBalance {
                        need: total,
                        have: sender_acct.balance_mol,
                    });
                }
                sender_acct.balance_mol -= total;
                sender_acct.nonce += 1;
                let recv = self.accounts.entry(to.clone()).or_default();
                recv.balance_mol = recv.balance_mol.checked_add(*amount_mol).ok_or(CoreError::Overflow)?;
            }
            TxPayload::SubmitCampaign {
                target_id,
                name,
                disease,
                pdb_reference: _,
                pocket_seed_hex,
                min_affinity_mkcal,
                deposit_mol,
            } => {
                if *deposit_mol < MIN_CAMPAIGN_DEPOSIT_MOL {
                    return Err(CoreError::CampaignDepositTooLow(MIN_CAMPAIGN_DEPOSIT_MOL));
                }
                if target_id.len() < 3
                    || target_id.len() > 32
                    || !target_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                {
                    return Err(CoreError::InvalidBlock("invalid target_id charset/length".into()));
                }
                if name.is_empty() || name.len() > 80 || disease.len() > 80 || name.contains('<') || disease.contains('<') {
                    return Err(CoreError::InvalidBlock("invalid campaign metadata".into()));
                }
                if self.campaigns.contains_key(target_id)
                    || all_holo_targets().iter().any(|t| t.target_id == *target_id)
                {
                    return Err(CoreError::CampaignExists(target_id.clone()));
                }
                let seed_bytes = hex::decode(pocket_seed_hex)
                    .map_err(|_| CoreError::InvalidBlock("invalid pocket_seed_hex".into()))?;
                if seed_bytes.len() != 32 {
                    return Err(CoreError::InvalidBlock("pocket_seed must be 32 bytes".into()));
                }
                let mut pocket_seed = [0u8; 32];
                pocket_seed.copy_from_slice(&seed_bytes);

                let total = deposit_mol.checked_add(tx.fee_mol).ok_or(CoreError::Overflow)?;
                if sender_acct.balance_mol < total {
                    return Err(CoreError::InsufficientBalance {
                        need: total,
                        have: sender_acct.balance_mol,
                    });
                }
                sender_acct.balance_mol -= total;
                sender_acct.nonce += 1;

                // 50% burned forever (deflationary utility), 50% funds miner discovery bonus!
                let burned = deposit_mol / 2;
                let bonus = deposit_mol - burned;
                self.total_burned_mol = self.total_burned_mol.saturating_add(burned);

                let safe_ref = format!("USER-SEED:{}", &hex::encode(pocket_seed)[..12]);
                let target = build_target(
                    target_id.clone(),
                    name.clone(),
                    disease.clone(),
                    safe_ref,
                    pocket_seed,
                    (*min_affinity_mkcal).clamp(-15_000, -4_500),
                );
                self.campaigns.insert(
                    target_id.clone(),
                    CampaignState {
                        target,
                        sponsor: tx.from.clone(),
                        bonus_pool_mol: bonus,
                        burned_mol: burned,
                        votes_mol: 0,
                        candidates_found: 0,
                        best_affinity_mkcal: 0,
                        best_formula: String::new(),
                    },
                );
            }
            TxPayload::VoteCampaign { target_id, weight_mol } => {
                if *weight_mol == 0 {
                    return Err(CoreError::InvalidBlock("vote weight must be > 0".into()));
                }
                if !self.campaigns.contains_key(target_id) {
                    return Err(CoreError::UnknownTarget(target_id.clone()));
                }
                // Real economic stake: debit weight_mol + fee (50% burned, 50% added to target's miner bonus pool)
                let need = tx.fee_mol.checked_add(*weight_mol).ok_or(CoreError::Overflow)?;
                if sender_acct.balance_mol < need {
                    return Err(CoreError::InsufficientBalance {
                        need,
                        have: sender_acct.balance_mol,
                    });
                }
                sender_acct.balance_mol -= need;
                sender_acct.nonce += 1;
                let burned = *weight_mol / 2;
                let bonus = *weight_mol - burned;
                self.total_burned_mol = self.total_burned_mol.saturating_add(burned);
                if let Some(c) = self.campaigns.get_mut(target_id) {
                    c.votes_mol = c.votes_mol.saturating_add(*weight_mol);
                    c.bonus_pool_mol = c.bonus_pool_mol.saturating_add(bonus);
                    c.burned_mol = c.burned_mol.saturating_add(burned);
                }
            }
        }
        Ok(tx.fee_mol)
    }

    /// Validate and apply a full block (`height >= 1`) atomically.
    pub fn apply_block(
        &mut self,
        block: &Block,
        prev_header: &BlockHeader,
        expected_difficulty: u64,
    ) -> Result<MolecularCandidate, CoreError> {
        let h = &block.header;
        if h.height != prev_header.height + 1 {
            return Err(CoreError::InvalidBlock(format!(
                "bad height: expected {}, got {}",
                prev_header.height + 1,
                h.height
            )));
        }
        if h.prev_hash != prev_header.block_hash() {
            return Err(CoreError::InvalidBlock("prev_hash mismatch".into()));
        }
        if h.difficulty != expected_difficulty {
            return Err(CoreError::InvalidBlock(format!(
                "difficulty mismatch: expected {expected_difficulty}, got {}",
                h.difficulty
            )));
        }
        if block.transactions.len() > MAX_TXS_PER_BLOCK {
            return Err(CoreError::InvalidBlock("too many transactions in block".into()));
        }
        if h.timestamp < prev_header.timestamp {
            return Err(CoreError::InvalidBlock("timestamp moves backwards".into()));
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if now > 0 && h.timestamp > now.saturating_add(MAX_FUTURE_BLOCK_TIME_SECS) {
            return Err(CoreError::InvalidBlock("block timestamp too far in the future".into()));
        }
        let expected_merkle = compute_merkle_root(&block.coinbase_payouts, &block.transactions);
        if h.merkle_root != expected_merkle {
            return Err(CoreError::InvalidBlock("merkle_root mismatch".into()));
        }

        // 1. Enforce consensus target rotation (from height 1 on Mainnet, height >= 6,500 on Testnet)
        //    and verify MolHash PoUW in < 1 ms on CPU!
        let enforce_target = self.chain_id != TESTNET_CHAIN_ID || h.height >= TESTNET_TARGET_ENFORCEMENT_HEIGHT;
        if enforce_target {
            let expected_target = self.active_target_owned(h.height);
            if h.target_id != expected_target.target_id {
                return Err(CoreError::InvalidBlock(format!(
                    "target_id mismatch at height {}: expected {}, got {}",
                    h.height, expected_target.target_id, h.target_id
                )));
            }
        }
        let target_at_h = self
            .target_for_height(&h.target_id, h.height)
            .ok_or_else(|| CoreError::UnknownTarget(h.target_id.clone()))?;
        let candidate = evaluate_candidate_at_height(&h.pow_prefix(), &target_at_h, h.nonce, h.height);
        if candidate.affinity_mkcal != h.affinity_mkcal || candidate.ligand_hash != h.ligand_hash {
            return Err(CoreError::InvalidBlock("header molecular commitment mismatch".into()));
        }
        if let Some(ref claimed) = block.candidate {
            if claimed.formula != candidate.formula
                || claimed.affinity_mkcal != candidate.affinity_mkcal
                || claimed.proof_hash != candidate.proof_hash
            {
                return Err(CoreError::InvalidBlock("block candidate payload does not match PoUW".into()));
            }
        }
        if candidate.affinity_mkcal > target_at_h.min_affinity_mkcal {
            return Err(CoreError::InvalidBlock(format!(
                "binding affinity {} mkcal/mol did not meet campaign threshold {}",
                candidate.affinity_mkcal, target_at_h.min_affinity_mkcal
            )));
        }
        let diff_target = difficulty_to_target(h.difficulty);
        if !hash_meets_target(&candidate.proof_hash, &diff_target) {
            return Err(CoreError::InvalidBlock("PoUW proof_hash above difficulty target".into()));
        }

        // 2. Apply transactions on a cloned state for atomicity.
        let mut next = self.clone();
        let mut total_fees: u64 = 0;
        for tx in &block.transactions {
            let fee = next.apply_tx(tx)?;
            total_fees = total_fees.checked_add(fee).ok_or(CoreError::Overflow)?;
        }

        // 3. Compute exact coinbase reward = block subsidy + tx fees + campaign bonus payout (up to 5% of pool).
        let subsidy = block_reward_mol(h.height);
        let mut campaign_bonus: u64 = 0;
        if let Some(cs) = next.campaigns.get_mut(&h.target_id) {
            cs.candidates_found += 1;
            if cs.candidates_found == 1 || candidate.affinity_mkcal < cs.best_affinity_mkcal {
                cs.best_affinity_mkcal = candidate.affinity_mkcal;
                cs.best_formula = candidate.formula.clone();
            }
            if cs.bonus_pool_mol > 0 {
                // Release 5% of remaining campaign bonus pool (min 1 CURA if available) to the miner
                campaign_bonus = (cs.bonus_pool_mol / 20).max(MOL_PER_CURA.min(cs.bonus_pool_mol));
                cs.bonus_pool_mol -= campaign_bonus;
            }
        }

        let max_coinbase = subsidy
            .checked_add(total_fees)
            .and_then(|v| v.checked_add(campaign_bonus))
            .ok_or(CoreError::Overflow)?;

        if block.coinbase_payouts.is_empty() {
            return Err(CoreError::InvalidBlock("missing coinbase payout".into()));
        }
        const MAX_COINBASE_PAYOUTS: usize = 512;
        if block.coinbase_payouts.len() > MAX_COINBASE_PAYOUTS {
            return Err(CoreError::InvalidBlock(format!(
                "too many coinbase payouts: {} > {MAX_COINBASE_PAYOUTS}",
                block.coinbase_payouts.len()
            )));
        }
        let mut paid: u64 = 0;
        for out in &block.coinbase_payouts {
            validate_address(&out.address)?;
            if out.amount_mol == 0 {
                return Err(CoreError::InvalidBlock("zero-value coinbase payout".into()));
            }
            paid = paid.checked_add(out.amount_mol).ok_or(CoreError::Overflow)?;
        }
        if paid > max_coinbase {
            return Err(CoreError::InvalidBlock(format!(
                "coinbase overpay: {paid} > {max_coinbase}"
            )));
        }

        for out in &block.coinbase_payouts {
            let acct = next.accounts.entry(out.address.clone()).or_default();
            acct.balance_mol = acct
                .balance_mol
                .checked_add(out.amount_mol)
                .ok_or(CoreError::Overflow)?;
        }

        next.total_minted_mol = next.total_minted_mol.saturating_add(subsidy);
        next.cumulative_work = next.cumulative_work.saturating_add(h.difficulty as u128);
        if h.height == V3_ACTIVATION_HEIGHT {
            for t in v3_holo_targets() {
                if let Some(cs) = next.campaigns.get_mut(&t.target_id) {
                    cs.target = t;
                }
            }
        }
        *self = next;
        Ok(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn tokenomics_halving_and_tail_emission() {
        assert_eq!(block_reward_mol(0), 0); // 0% pre-mine
        assert_eq!(block_reward_mol(1), 10 * MOL_PER_CURA);
        assert_eq!(block_reward_mol(HALVING_INTERVAL), 10 * MOL_PER_CURA);
        assert_eq!(block_reward_mol(HALVING_INTERVAL + 1), 5 * MOL_PER_CURA);
        assert_eq!(block_reward_mol(HALVING_INTERVAL * 2 + 1), 250_000_000);
        assert_eq!(block_reward_mol(HALVING_INTERVAL * 10 + 1), TAIL_EMISSION_MOL);
    }

    #[test]
    fn address_encoding_and_campaign_burn_bonus() {
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let pk = sk.verifying_key().to_bytes();
        let addr = pubkey_to_address(&pk);
        assert!(addr.starts_with("cura1"));
        assert!(validate_address(&addr).is_ok());

        let mut st = ChainState::new_genesis();
        st.accounts.insert(
            addr.clone(),
            AccountState {
                balance_mol: 500 * MOL_PER_CURA,
                nonce: 0,
            },
        );

        let mut tx = Transaction {
            chain_id: MAINNET_CHAIN_ID,
            from: addr.clone(),
            pubkey_hex: hex::encode(pk),
            nonce: 0,
            fee_mol: MIN_TX_FEE_MOL,
            payload: TxPayload::SubmitCampaign {
                target_id: "TARGET-LAB-99".into(),
                name: "Klebsiella NDM-1".into(),
                disease: "Carbapenem-Resistant Enterobacteriaceae".into(),
                pdb_reference: "PDB:4EYL".into(),
                pocket_seed_hex: hex::encode([9u8; 32]),
                min_affinity_mkcal: -4500,
                deposit_mol: 200 * MOL_PER_CURA,
            },
            signature_hex: String::new(),
        };
        let sig = sk.sign(&tx.signing_bytes());
        tx.signature_hex = hex::encode(sig.to_bytes());

        st.apply_tx(&tx).expect("campaign tx should succeed");
        assert_eq!(st.total_burned_mol, 100 * MOL_PER_CURA); // 50% burned!
        assert_eq!(st.campaigns["TARGET-LAB-99"].bonus_pool_mol, 100 * MOL_PER_CURA); // 50% miner bonus!
    }

    #[test]
    fn apply_block_enforces_active_target_id_on_mainnet() {
        let mut st = ChainState::new_genesis();
        st.chain_id = MAINNET_CHAIN_ID;
        let genesis = genesis_block(false);
        let expected_target = st.active_target_owned(1);
        let wrong_target = st
            .campaigns
            .values()
            .find(|c| c.target.target_id != expected_target.target_id)
            .expect("multiple campaigns exist")
            .target
            .clone();

        let sk = SigningKey::from_bytes(&[3u8; 32]);
        let miner_addr = pubkey_to_address(&sk.verifying_key().to_bytes());
        let payouts = vec![PayoutOutput {
            address: miner_addr.clone(),
            amount_mol: block_reward_mol(1),
        }];
        let merkle = compute_merkle_root(&payouts, &[]);
        let mut header = BlockHeader {
            version: 1,
            height: 1,
            prev_hash: genesis.header.block_hash(),
            merkle_root: merkle,
            timestamp: genesis.header.timestamp + 60,
            difficulty: 1,
            target_id: wrong_target.target_id.clone(),
            miner_address: miner_addr,
            nonce: 0,
            affinity_mkcal: 0,
            ligand_hash: [0u8; 32],
        };
        let diff_target = difficulty_to_target(1);
        let mut found = None;
        for nonce in 0..100_000u64 {
            let cand = evaluate_candidate_at_height(&header.pow_prefix(), &wrong_target, nonce, 1);
            if cand.affinity_mkcal <= wrong_target.min_affinity_mkcal
                && hash_meets_target(&cand.proof_hash, &diff_target)
            {
                header.nonce = nonce;
                header.affinity_mkcal = cand.affinity_mkcal;
                header.ligand_hash = cand.ligand_hash;
                found = Some(cand);
                break;
            }
        }
        let cand = found.expect("should find difficulty-1 candidate");
        let block = Block {
            header,
            coinbase_payouts: payouts,
            transactions: vec![],
            candidate: Some(cand),
        };
        let err = st.apply_block(&block, &genesis.header, 1).unwrap_err();
        assert!(
            err.to_string().contains("target_id mismatch"),
            "expected target_id mismatch error, got: {err}"
        );
    }

    #[test]
    fn validate_address_rejects_uppercase_and_non_bech32m() {
        let sk = SigningKey::from_bytes(&[11u8; 32]);
        let addr = pubkey_to_address(&sk.verifying_key().to_bytes());
        assert!(validate_address(&addr).is_ok());
        assert!(validate_address(&addr.to_ascii_uppercase()).is_err());
    }

    #[test]
    fn funded_user_campaign_and_votes_enter_season_rotation() {
        use ed25519_dalek::Signer;
        let mut st = ChainState::new_genesis();
        let h_base = SEASON_ROTATION_HEIGHT + 10;

        // With zero stake, season rotation matches the built-in pool verbatim.
        let season_pool = season_targets_for_height(h_base);
        for offset in 0..season_pool.len() as u64 {
            let h = h_base + offset;
            assert_eq!(
                st.active_target_owned(h).target_id,
                season_pool[(h as usize) % season_pool.len()].target_id
            );
        }

        // Submit a funded user campaign at height >= SEASON_ROTATION_HEIGHT.
        let sk = SigningKey::from_bytes(&[21u8; 32]);
        let pk = sk.verifying_key().to_bytes();
        let addr = pubkey_to_address(&pk);
        st.accounts.entry(addr.clone()).or_default().balance_mol = 1_000 * MOL_PER_CURA;

        let chain_id = st.chain_id;
        let sign_tx = |nonce: u64, payload: TxPayload| {
            let mut tx = Transaction {
                chain_id,
                from: addr.clone(),
                pubkey_hex: hex::encode(pk),
                nonce,
                fee_mol: MIN_TX_FEE_MOL,
                payload,
                signature_hex: String::new(),
            };
            let sig = sk.sign(&tx.signing_bytes());
            tx.signature_hex = hex::encode(sig.to_bytes());
            tx
        };

        let submit_tx = sign_tx(
            0,
            TxPayload::SubmitCampaign {
                target_id: "USER-CANCER-01".into(),
                name: "User Oncology Target".into(),
                disease: "Oncology".into(),
                pdb_reference: "CUSTOM".into(),
                pocket_seed_hex: hex::encode([0x42u8; 32]),
                min_affinity_mkcal: -7_000,
                deposit_mol: MIN_CAMPAIGN_DEPOSIT_MOL,
            },
        );
        st.apply_tx(&submit_tx).expect("SubmitCampaign should succeed");

        // The funded user campaign MUST now appear in active_target_owned rotation (at slot 0, highest stake).
        let new_pool_len = season_pool.len() + 1;
        let mut seen_user = false;
        for offset in 0..new_pool_len as u64 {
            if st.active_target_owned(h_base + offset).target_id == "USER-CANCER-01" {
                seen_user = true;
                break;
            }
        }
        assert!(seen_user, "funded user campaign must rotate into active_target_owned after SEASON_ROTATION_HEIGHT");

        // Voting on a genesis target with higher stake pulls it to rank 0 ahead of USER-CANCER-01.
        let vote_tx = sign_tx(
            1,
            TxPayload::VoteCampaign {
                target_id: "TARGET-001".into(),
                weight_mol: 200 * MOL_PER_CURA,
            },
        );
        st.apply_tx(&vote_tx).expect("VoteCampaign should succeed");
        let ranked_pool_len = season_pool.len() + 2;
        let slot0_height = ((h_base / ranked_pool_len as u64) + 1) * ranked_pool_len as u64;
        assert_eq!(st.active_target_owned(slot0_height).target_id, "TARGET-001");
        assert_eq!(st.active_target_owned(slot0_height + 1).target_id, "USER-CANCER-01");
    }
}
