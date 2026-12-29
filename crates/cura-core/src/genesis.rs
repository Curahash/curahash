//! Deterministic CuraHash genesis block definition (mainnet & testnet).

use crate::{Block, BlockHeader, PayoutOutput, compute_merkle_root};
use cura_pouw::{difficulty_to_target, evaluate_candidate, genesis_targets};

/// Create the deterministic Fair-Launch Genesis Block (`height = 0`, `0 CURA` pre-mine).
pub fn genesis_block(testnet: bool) -> Block {
    let tag = if testnet {
        "CURAHASH_TESTNET_GENESIS_2026_OPEN_ANTIBIOTIC_DISCOVERY"
    } else {
        "CURAHASH_MAINNET_GENESIS_2026_OPEN_ANTIBIOTIC_DISCOVERY"
    };
    let prev_hash = *blake3::hash(tag.as_bytes()).as_bytes();
    let initial_diff = if testnet { 64 } else { 2048 };
    let header = BlockHeader {
        version: 1,
        height: 0,
        prev_hash,
        merkle_root: compute_merkle_root(&[], &[]),
        timestamp: 1_798_329_600, // 2026-12-27 00:00:00 UTC
        difficulty: initial_diff,
        target_id: "TARGET-001".to_string(),
        miner_address: String::new(),
        nonce: 0,
        affinity_mkcal: 0,
        ligand_hash: [0u8; 32],
    };
    Block {
        header,
        coinbase_payouts: vec![],
        transactions: vec![],
        candidate: None,
    }
}

