//! Proof-of-Useful-Work target & difficulty threshold helpers.

pub fn hash_meets_target(hash: &[u8; 32], target: &[u8; 32]) -> bool {
    for i in 0..32 {
        if hash[i] < target[i] {
            return true;
        }
        if hash[i] > target[i] {
            return false;
        }
    }
    true
}

pub fn difficulty_to_target(difficulty: u64) -> [u8; 32] {
    let diff = difficulty.max(1) as u128;
    let top = u128::MAX / diff;
    let mut out = [0xFFu8; 32];
    out[0..16].copy_from_slice(&top.to_be_bytes());
    out
}


