//! CuraHash block Merkle root & LWMA difficulty retargeting consensus rules.

use blake3;
use crate::{BlockHeader, LWMA_WINDOW, PayoutOutput, TARGET_BLOCK_TIME_SECS, Transaction};

/// Compute BLAKE3 Merkle root over coinbase payouts + transactions.
pub fn compute_merkle_root(payouts: &[PayoutOutput], txs: &[Transaction]) -> [u8; 32] {
    let mut leaves: Vec<[u8; 32]> = Vec::with_capacity(1 + txs.len());
    let mut cb = blake3::Hasher::new();
    cb.update(b"CURAHASH_COINBASE_V1");
    for p in payouts {
        cb.update(p.address.as_bytes());
        cb.update(&p.amount_mol.to_le_bytes());
    }
    leaves.push(*cb.finalize().as_bytes());
    for tx in txs {
        leaves.push(tx.txid());
    }
    while leaves.len() > 1 {
        let mut next = Vec::with_capacity(leaves.len().div_ceil(2));
        for pair in leaves.chunks(2) {
            let mut h = blake3::Hasher::new();
            h.update(&pair[0]);
            h.update(pair.get(1).unwrap_or(&pair[0]));
            next.push(*h.finalize().as_bytes());
        }
        leaves = next;
    }
    leaves[0]
}


/// LWMA (Linearly Weighted Moving Average) difficulty adjustment targeting 60s blocks.
pub fn next_difficulty(recent_headers: &[BlockHeader], min_difficulty: u64) -> u64 {
    if recent_headers.is_empty() {
        return min_difficulty;
    }
    let last = recent_headers.last().unwrap();
    if recent_headers.len() < 3 {
        return last.difficulty.max(min_difficulty);
    }
    let window = recent_headers.len().min(LWMA_WINDOW);
    let slice = &recent_headers[recent_headers.len() - window..];

    let mut weighted_solvetimes: u128 = 0;
    let mut sum_diff: u128 = 0;
    let mut weight_sum: u128 = 0;

    for i in 1..slice.len() {
        let dt = slice[i]
            .timestamp
            .saturating_sub(slice[i - 1].timestamp)
            .clamp(1, TARGET_BLOCK_TIME_SECS * 6);
        let w = i as u128;
        weighted_solvetimes += w * (dt as u128);
        sum_diff += slice[i].difficulty as u128;
        weight_sum += w;
    }

    let avg_diff = (sum_diff / ((slice.len() - 1) as u128)).max(min_difficulty as u128);
    let target_weighted = weight_sum * (TARGET_BLOCK_TIME_SECS as u128);
    let raw_next = (avg_diff * target_weighted) / weighted_solvetimes.max(1);

    // Clamp single-block step to [0.5x, 2.0x] to prevent oscillation attacks.
    let lo = (last.difficulty / 2).max(min_difficulty);
    let hi = last.difficulty.saturating_mul(2).max(min_difficulty);
    (raw_next.min(u64::MAX as u128) as u64).clamp(lo, hi)
}

