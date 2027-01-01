//! Built-in Solo & PPLNS Pool engine directly inside every `cura-node`.
//! Hardened v0.4.0: share deduplication, PPLNS coinbase template lock, per-worker VarDiff,
//! server-verified hashrate, and anti-DoS worker tracking.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use cura_core::PayoutOutput;
use serde::{Deserialize, Serialize};

const MAX_SEEN_SHARES: usize = 50_000;
const MAX_ISSUED_TEMPLATES: usize = 512;
const MAX_WORKERS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PoolMode {
    Solo,
    Pplns,
    Disabled,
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
    #[serde(default)]
    pub last_share_ts: u64,
    pub current_share_diff: u64,
    /// Previous VarDiff kept valid during a 30s Stratum-style grace window for in-flight shares.
    #[serde(skip)]
    pub prev_share_diff: u64,
    #[serde(skip)]
    pub prev_diff_until: u64,
    #[serde(skip)]
    pub last_vardiff_ts: u64,
    /// Server-verified effective hashrate derived from accepted PoUW work (ligands/s).
    pub est_hashrate_lps: f64,
    /// Self-reported GPU telemetry (ligands/s), displayed separately from verified rate.
    pub reported_hashrate_lps: f64,
    pub mode: String,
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
    pub total_shares_accepted: u64,
    pub blocks_found: u64,
    pub est_pool_hashrate_lps: f64,
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolSnapshot {
    pub total_shares_accepted: u64,
    pub blocks_found: u64,
    pub workers: BTreeMap<String, WorkerStats>,
    pub window: VecDeque<ShareRecord>,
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
    pub total_shares_accepted: u64,
    seen_share_set: HashSet<([u8; 32], u64, String)>,
    seen_share_order: VecDeque<([u8; 32], u64, String)>,
    issued_templates: BTreeMap<[u8; 32], Vec<PayoutOutput>>,
    issued_template_order: VecDeque<[u8; 32]>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn sanitize_worker_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
        .take(32)
        .collect();
    if cleaned.is_empty() {
        "worker".to_string()
    } else {
        cleaned
    }
}

impl BuiltinPool {
    pub fn new(
        mode: PoolMode,
        fee_bps: u16,
        fee_address: String,
        pplns_window: usize,
        share_difficulty: u64,
    ) -> Self {
        Self {
            mode,
            fee_bps: fee_bps.min(1000), // cap at 10%
            fee_address,
            pplns_window: pplns_window.max(10),
            share_difficulty: share_difficulty.max(16),
            shares: VecDeque::new(),
            workers: BTreeMap::new(),
            blocks_found: 0,
            total_shares_accepted: 0,
            seen_share_set: HashSet::new(),
            seen_share_order: VecDeque::new(),
            issued_templates: BTreeMap::new(),
            issued_template_order: VecDeque::new(),
        }
    }

    /// Record an issued PPLNS work template merkle root so submitted blocks cannot redirect coinbase payouts.
    /// Register or refresh a worker on getwork/submitblock so both SOLO and PPLNS workers appear live.
    pub fn record_worker_heartbeat(&mut self, address: &str, worker: &str, mode: &str, reported_lps: f64) {
        let now = now_secs();
        let wname = sanitize_worker_name(worker);
        let key = format!("{address}.{wname}");
        if !self.workers.contains_key(&key) && self.workers.len() >= MAX_WORKERS {
            if let Some(oldest_k) = self
                .workers
                .iter()
                .min_by_key(|(_, w)| w.last_seen)
                .map(|(k, _)| k.clone())
            {
                self.workers.remove(&oldest_k);
            }
        }
        let base_diff = self.share_difficulty;
        let w = self.workers.entry(key).or_insert_with(|| WorkerStats {
            address: address.to_string(),
            worker: wname,
            shares_accepted: 0,
            shares_rejected: 0,
            best_affinity_mkcal: 0,
            last_seen: now,
            last_share_ts: now,
            current_share_diff: base_diff,
            prev_share_diff: base_diff,
            prev_diff_until: 0,
            last_vardiff_ts: now,
            est_hashrate_lps: 0.0,
            reported_hashrate_lps: 0.0,
            mode: mode.to_string(),
        });
        w.last_seen = now;
        if w.last_share_ts == 0 { w.last_share_ts = now; }
        w.mode = mode.to_string();
        if reported_lps.is_finite() && reported_lps > 0.0 && reported_lps < 1e12 {
            w.reported_hashrate_lps = reported_lps;
        }
    }

    pub fn register_template(&mut self, merkle_root: [u8; 32], payouts: Vec<PayoutOutput>) {
        if self.issued_templates.contains_key(&merkle_root) {
            return;
        }
        self.issued_templates.insert(merkle_root, payouts);
        self.issued_template_order.push_back(merkle_root);
        while self.issued_template_order.len() > MAX_ISSUED_TEMPLATES {
            if let Some(old) = self.issued_template_order.pop_front() {
                self.issued_templates.remove(&old);
            }
        }
    }

    /// Verify that a submitted PPLNS block uses an authentic coinbase payout template issued by this pool.
    pub fn is_valid_pool_template(&self, merkle_root: &[u8; 32], payouts: &[PayoutOutput]) -> bool {
        if self.mode == PoolMode::Solo {
            return true;
        }
        match self.issued_templates.get(merkle_root) {
            Some(expected) => expected == payouts,
            None => false,
        }
    }

    /// Return the VarDiff share difficulty assigned to this worker (targeting ~1 share / 10s).
    /// Automatically decays difficulty if a worker goes > 45s without a share (e.g. stricter PDB pocket).
    pub fn worker_share_difficulty(&self, address: &str, worker: &str, net_diff: u64) -> u64 {
        let wname = sanitize_worker_name(worker);
        let key = format!("{address}.{wname}");
        let now = now_secs();
        let d = self
            .workers
            .get(&key)
            .map(|w| {
                let ref_ts = if w.last_share_ts > 0 { w.last_share_ts } else if w.last_vardiff_ts > 0 { w.last_vardiff_ts } else { w.last_seen };
                let idle = now.saturating_sub(ref_ts);
                if idle > 45 {
                    let steps = ((idle - 15) / 30).min(20) as u32;
                    w.current_share_diff >> steps
                } else {
                    w.current_share_diff
                }
            })
            .unwrap_or(self.share_difficulty);
        let max_share = (net_diff / 4).max(self.share_difficulty);
        d.max(self.share_difficulty).min(max_share)
    }

    /// Return the minimum difficulty accepted for an incoming share from this worker,
    /// honoring a 30s Stratum-style grace window for in-flight shares after VarDiff increases.
    pub fn worker_accept_difficulty(&self, address: &str, worker: &str, net_diff: u64) -> u64 {
        let cur = self.worker_share_difficulty(address, worker, net_diff);
        let wname = sanitize_worker_name(worker);
        let key = format!("{address}.{wname}");
        let now = now_secs();
        let d = self
            .workers
            .get(&key)
            .map(|w| {
                if w.prev_share_diff > 0 && now <= w.prev_diff_until {
                    cur.min(w.prev_share_diff)
                } else {
                    cur
                }
            })
            .unwrap_or(cur);
        d.max(self.share_difficulty).min(net_diff.max(self.share_difficulty))
    }

    pub fn record_share(
        &mut self,
        address: &str,
        worker: &str,
        prev_hash: [u8; 32],
        nonce: u64,
        target_id: &str,
        diff: u64,
        affinity_mkcal: i32,
        reported_lps: f64,
        net_diff: u64,
    ) -> Result<(), &'static str> {
        let dedup_key = (prev_hash, nonce, target_id.to_string());
        if self.seen_share_set.contains(&dedup_key) {
            return Err("duplicate share");
        }
        self.seen_share_set.insert(dedup_key.clone());
        self.seen_share_order.push_back(dedup_key);
        while self.seen_share_order.len() > MAX_SEEN_SHARES {
            if let Some(old) = self.seen_share_order.pop_front() {
                self.seen_share_set.remove(&old);
            }
        }

        let now = now_secs();
        let wname = sanitize_worker_name(worker);
        let key = format!("{address}.{wname}");
        if !self.workers.contains_key(&key) && self.workers.len() >= MAX_WORKERS {
            // Evict oldest inactive worker before inserting
            if let Some(oldest_k) = self
                .workers
                .iter()
                .min_by_key(|(_, w)| w.last_seen)
                .map(|(k, _)| k.clone())
            {
                self.workers.remove(&oldest_k);
            }
        }

        let base_diff = self.share_difficulty;
        let entry = self.workers.entry(key.clone()).or_insert_with(|| WorkerStats {
            address: address.to_string(),
            worker: wname.clone(),
            shares_accepted: 0,
            shares_rejected: 0,
            best_affinity_mkcal: 0,
            last_seen: now,
            last_share_ts: now,
            current_share_diff: base_diff,
            prev_share_diff: base_diff,
            prev_diff_until: now + 30,
            last_vardiff_ts: 0,
            est_hashrate_lps: 0.0,
            reported_hashrate_lps: 0.0,
            mode: "pplns".to_string(),
        });
        entry.shares_accepted += 1;
        if entry.shares_accepted == 1 || affinity_mkcal < entry.best_affinity_mkcal {
            entry.best_affinity_mkcal = affinity_mkcal;
        }
        entry.last_seen = now;
        entry.last_share_ts = now;
        // Do not clobber current_share_diff when an in-flight grace-window share arrives at prev_share_diff.
        if reported_lps.is_finite() && reported_lps > 0.0 && reported_lps < 1e12 {
            entry.reported_hashrate_lps = reported_lps;
        }

        self.total_shares_accepted += 1;
        self.shares.push_back(ShareRecord {
            address: address.to_string(),
            worker: wname,
            difficulty: diff,
            affinity_mkcal,
            timestamp: now,
        });
        while self.shares.len() > self.pplns_window {
            self.shares.pop_front();
        }
        self.recompute_hashrates_and_vardiff(now, net_diff);
        Ok(())
    }

    /// Increment reject count ONLY for already-registered workers (prevents unauthenticated memory DoS).
    pub fn record_reject(&mut self, address: &str, worker: &str) {
        let wname = sanitize_worker_name(worker);
        let key = format!("{address}.{wname}");
        if let Some(entry) = self.workers.get_mut(&key) {
            entry.shares_rejected += 1;
            entry.last_seen = now_secs();
        }
    }

    fn recompute_hashrates_and_vardiff(&mut self, now: u64, net_diff: u64) {
        let cutoff = now.saturating_sub(120);
        let mut work_by_worker: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
        for s in &self.shares {
            if s.timestamp >= cutoff {
                let k = format!("{}.{}", s.address, s.worker);
                let e = work_by_worker.entry(k).or_insert((0, 0, s.timestamp));
                e.0 = e.0.saturating_add(s.difficulty);
                e.1 += 1;
                e.2 = e.2.min(s.timestamp);
            }
        }
        for (k, w) in self.workers.iter_mut() {
            if let Some(&(work, count, first_ts)) = work_by_worker.get(k) {
                let span = now.saturating_sub(first_ts).max(5) as f64;
                // Each share of difficulty D represents ~D * 64 expected PoUW evaluations (accounting for affinity pass rate)
                let verified_lps = ((work as f64) * 64.0) / span;
                w.est_hashrate_lps = verified_lps;
                // VarDiff: retarget at most once every 10s, targeting ~1 share every 8-12s,
                // keeping prev_share_diff valid for 30s so in-flight GPU shares are not rejected.
                let shares_per_min = (count as f64) * 60.0 / span;
                if now.saturating_sub(w.last_vardiff_ts) >= 10 {
                    let old_d = w.current_share_diff;
                    let mut new_d = old_d;
                    if shares_per_min > 12.0 {
                        let ratio = (shares_per_min / 6.0).clamp(2.0, 8.0) as u64;
                        let max_share = (net_diff / 4).max(self.share_difficulty);
                        new_d = (old_d.saturating_mul(ratio)).min(max_share);
                    } else if shares_per_min < 2.0 && old_d > self.share_difficulty {
                        new_d = (old_d / 2).max(self.share_difficulty);
                    }
                    if new_d != old_d {
                        if new_d > old_d {
                            w.prev_share_diff = if now <= w.prev_diff_until && w.prev_share_diff > 0 {
                                w.prev_share_diff.min(old_d)
                            } else {
                                old_d
                            };
                            w.prev_diff_until = now + 30;
                        }
                        w.current_share_diff = new_d;
                        w.last_vardiff_ts = now;
                    }
                }
            } else if now.saturating_sub(w.last_seen) > 120 {
                w.est_hashrate_lps = 0.0;
            }
        }
    }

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
        if self.fee_bps > 0 && !self.fee_address.is_empty() {
            let fee_weight = ((grand as u128 * self.fee_bps as u128) / 10_000) as u64;
            if fee_weight > 0 {
                *totals.entry(self.fee_address.clone()).or_default() += fee_weight;
            }
        }
        totals
            .into_iter()
            .map(|(address, weight)| PayoutOutput {
                address,
                amount_mol: weight,
            })
            .collect()
    }

    pub fn save_to_disk(&self, datadir: &std::path::Path) {
        let snap = PoolSnapshot {
            total_shares_accepted: self.total_shares_accepted,
            blocks_found: self.blocks_found,
            workers: self.workers.clone(),
            window: self.shares.clone(),
        };
        if let Ok(json) = serde_json::to_string(&snap) {
            let tmp = datadir.join("pool_state.json.tmp");
            let dst = datadir.join("pool_state.json");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &dst);
            }
        }
    }

    pub fn load_from_disk(&mut self, datadir: &std::path::Path) {
        let dst = datadir.join("pool_state.json");
        if let Ok(raw) = std::fs::read_to_string(&dst) {
            if let Ok(snap) = serde_json::from_str::<PoolSnapshot>(&raw) {
                self.total_shares_accepted = snap.total_shares_accepted;
                self.blocks_found = snap.blocks_found;
                self.workers = snap.workers;
                self.shares = snap.window;
            }
        }
    }

    pub fn stats(&self) -> PoolStats {
        let now = now_secs();
        let cutoff = now.saturating_sub(120);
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
            total_shares_accepted: self.total_shares_accepted,
            blocks_found: self.blocks_found,
            est_pool_hashrate_lps,
        }
    }
}
