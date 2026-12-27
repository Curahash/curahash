//! Built-in Solo & PPLNS Pool engine directly inside every `cura-node`.
//! Any node operator can run `--pool-mode solo` or `--pool-mode pplns` with zero external pool software.

use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use cura_core::PayoutOutput;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PoolMode {
    Solo,
    Pplns,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareRecord {
    pub address: String,
    pub worker: String,
    pub difficulty: u64,
    pub affinity_mkcal: i32,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerStats {
    pub address: String,
    pub worker: String,
    pub shares_accepted: u64,
    pub shares_rejected: u64,
    pub best_affinity_mkcal: i32,
    pub last_seen: u64,
    pub est_hashrate_lps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolStats {
    pub mode: PoolMode,
    pub fee_bps: u16,
    pub fee_address: String,
    pub pplns_window: usize,
    pub share_difficulty: u64,
    pub active_workers: usize,
    pub total_shares_window: usize,
    pub blocks_found: u64,
    pub est_pool_hashrate_lps: f64,
}

pub struct BuiltinPool {
    pub mode: PoolMode,
    pub fee_bps: u16,
    pub fee_address: String,
    pub pplns_window: usize,
    pub share_difficulty: u64,
    pub shares: VecDeque<ShareRecord>,
    pub workers: BTreeMap<String, WorkerStats>,
    pub blocks_found: u64,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl BuiltinPool {
    pub fn new(mode: PoolMode, fee_bps: u16, fee_address: String, pplns_window: usize, share_difficulty: u64) -> Self {
        Self {
            mode,
            fee_bps: fee_bps.min(1000), // cap at 10%
            fee_address,
            pplns_window: pplns_window.max(10),
            share_difficulty: share_difficulty.max(4),
            shares: VecDeque::new(),
            workers: BTreeMap::new(),
            blocks_found: 0,
        }
    }

    pub fn record_share(&mut self, address: &str, worker: &str, diff: u64, affinity_mkcal: i32, reported_lps: f64) {
        let now = now_secs();
        let key = format!("{address}.{worker}");
        let entry = self.workers.entry(key).or_insert_with(|| WorkerStats {
            address: address.to_string(),
            worker: worker.to_string(),
            shares_accepted: 0,
            shares_rejected: 0,
            best_affinity_mkcal: 0,
            last_seen: now,
            est_hashrate_lps: 0.0,
        });
        entry.shares_accepted += 1;
        if entry.shares_accepted == 1 || affinity_mkcal < entry.best_affinity_mkcal {
            entry.best_affinity_mkcal = affinity_mkcal;
        }
        entry.last_seen = now;
        if reported_lps > 0.0 { entry.est_hashrate_lps = reported_lps; }

        self.shares.push_back(ShareRecord {
            address: address.to_string(),
            worker: worker.to_string(),
            difficulty: diff,
            affinity_mkcal,
            timestamp: now,
        });
        while self.shares.len() > self.pplns_window {
            self.shares.pop_front();
        }
        self.recompute_hashrates(now);
    }

    pub fn record_reject(&mut self, address: &str, worker: &str) {
        let now = now_secs();
        let key = format!("{address}.{worker}");
        let entry = self.workers.entry(key).or_insert_with(|| WorkerStats {
            address: address.to_string(),
            worker: worker.to_string(),
            shares_accepted: 0,
            shares_rejected: 0,
            best_affinity_mkcal: 0,
            last_seen: now,
            est_hashrate_lps: 0.0,
        });
        entry.shares_rejected += 1;
        entry.last_seen = now;
    }

    fn recompute_hashrates(&mut self, now: u64) {
        let cutoff = now.saturating_sub(300);
        let mut by_worker: BTreeMap<String, u64> = BTreeMap::new();
        for s in &self.shares {
            if s.timestamp >= cutoff {
                *by_worker.entry(format!("{}.{}", s.address, s.worker)).or_default() += s.difficulty;
            }
        }
        for (k, w) in self.workers.iter_mut() {
            let work = by_worker.get(k).copied().unwrap_or(0);
            if w.est_hashrate_lps <= 0.0 { w.est_hashrate_lps = (work as f64) / 300.0; }
        }
    }

    /// Compute coinbase payout weights for the next block template.
    /// In Solo mode returns empty (100% to submitting miner).
    /// In PPLNS mode returns proportional share weights (plus optional pool operator fee).
    pub fn pplns_weights(&self) -> Vec<PayoutOutput> {
        if self.mode == PoolMode::Solo || self.shares.is_empty() {
            return vec![];
        }
        let mut totals: BTreeMap<String, u64> = BTreeMap::new();
        let mut grand: u64 = 0;
        for s in &self.shares {
            *totals.entry(s.address.clone()).or_default() += s.difficulty;
            grand = grand.saturating_add(s.difficulty);
        }
        if grand == 0 {
            return vec![];
        }
        let mut out: Vec<PayoutOutput> = Vec::new();
        if self.fee_bps > 0 && !self.fee_address.is_empty() {
            let fee_weight = ((grand as u128 * self.fee_bps as u128) / 10_000) as u64;
            if fee_weight > 0 {
                *totals.entry(self.fee_address.clone()).or_default() += fee_weight;
            }
        }
        for (address, weight) in totals {
            out.push(PayoutOutput {
                address,
                amount_mol: weight,
            });
        }
        out
    }

    pub fn stats(&self) -> PoolStats {
        let now = now_secs();
        let cutoff = now.saturating_sub(300);
        let active_workers = self.workers.values().filter(|w| w.last_seen >= cutoff).count();
        let est_pool_hashrate_lps: f64 = self
            .workers
            .values()
            .filter(|w| w.last_seen >= cutoff)
            .map(|w| w.est_hashrate_lps)
            .sum();
        PoolStats {
            mode: self.mode,
            fee_bps: self.fee_bps,
            fee_address: self.fee_address.clone(),
            pplns_window: self.pplns_window,
            share_difficulty: self.share_difficulty,
            active_workers,
            total_shares_window: self.shares.len(),
            blocks_found: self.blocks_found,
            est_pool_hashrate_lps,
        }
    }
}
