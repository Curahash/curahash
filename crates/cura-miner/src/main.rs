//! CuraHash (CURA) All-in-One GPU/CPU Miner (`MolHash-V1`).
//! Supports NVIDIA, AMD, and Intel GPUs via portable OpenCL 1.2 + multi-threaded CPU fallback.

mod opencl;

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use clap::{Parser, ValueEnum};
use cura_core::{Block, BlockHeader, PayoutOutput, Transaction};
use cura_pouw::{
    difficulty_to_target, evaluate_candidate_at_height, genesis_targets, hash_meets_target, v3_holo_targets, V3_ACTIVATION_HEIGHT,
    MolecularCandidate, ProteinTarget,
};
use rand::Rng;
use rayon::prelude::*;
use serde::Deserialize;

use crate::opencl::{list_opencl_gpus, OpenClWorker};

#[derive(Debug, Clone, Copy, ValueEnum, PartialEq, Eq)]
enum BackendArg {
    /// Auto-detect NVIDIA / AMD / Intel GPUs via OpenCL, falling back to CPU
    Auto,
    /// OpenCL GPU backend (NVIDIA + AMD + Intel)
    Opencl,
    /// Multi-threaded CPU backend
    Cpu,
}

#[derive(Parser)]
#[command(
    name = "cura-miner",
    version = "1.0.1-testnet",
    about = "CuraHash (CURA) All-in-One GPU (NVIDIA/AMD/Intel) & CPU MolHash-V2 Miner"
)]
struct Cli {
    /// Node/Pool HTTP RPC URL
    #[arg(long, default_value = "http://127.0.0.1:8352")]
    node: String,
    /// Payout address (cura1...)
    #[arg(long, default_value = "")]
    address: String,
    /// Worker name reported to the node's built-in pool
    #[arg(long, default_value = "rig1")]
    worker: String,
    /// Compute backend: auto, opencl (NVIDIA/AMD/Intel), or cpu
    #[arg(long, value_enum, default_value_t = BackendArg::Auto)]
    backend: BackendArg,
    /// GPU device indices to use (e.g. "all", "0", "0,1")
    #[arg(long, default_value = "all")]
    devices: String,
    /// Ligands evaluated per GPU kernel batch
    #[arg(long, default_value_t = 131072)]
    batch_size: u32,
    /// Number of CPU threads when using CPU backend (0 = all logical cores)
    #[arg(long, default_value_t = 0)]
    threads: usize,
    /// List detected NVIDIA / AMD / Intel OpenCL GPUs and exit
    #[arg(long, default_value_t = false)]
    list_devices: bool,
    /// Run a bit-exact GPU-vs-CPU consensus self-test on all selected GPUs and exit
    #[arg(long, default_value_t = false)]
    self_test: bool,
    /// Mine in SOLO mode directly on any CuraHash pool node (100% block reward to your address)
    #[arg(long, default_value_t = false)]
    solo: bool,
    /// Stop after finding N blocks (0 = run forever)
    #[arg(long, default_value_t = 0)]
    max_blocks: u64,
}

#[derive(Debug, Deserialize)]
#[derive(Clone)]
struct WorkTemplate {
    header: BlockHeader,
    transactions: Vec<Transaction>,
    coinbase_payouts: Vec<PayoutOutput>,
    target: ProteinTarget,
    share_difficulty: u64,
    pool_mode: String,
}

fn select_gpus(devices_arg: &str) -> Result<Vec<opencl::GpuDeviceInfo>> {
    let all = list_opencl_gpus()?;
    if devices_arg.eq_ignore_ascii_case("all") {
        return Ok(all);
    }
    let indices: Vec<usize> = devices_arg
        .split(',')
        .filter_map(|s| s.trim().parse::<usize>().ok())
        .collect();
    Ok(all
        .into_iter()
        .filter(|d| indices.contains(&d.index))
        .collect())
}

fn run_gpu_self_test(devices_arg: &str) -> Result<()> {
    let gpus = select_gpus(devices_arg)?;
    if gpus.is_empty() {
        return Err(anyhow!("no OpenCL GPUs detected for --self-test"));
    }
    let targets = genesis_targets();
    let target = &targets[0];
    let prefix = b"curahash_bitexact_selftest_header_v1";
    let easy_target = difficulty_to_target(4);

    for gpu in gpus {
        println!(
            "[self-test] GPU #{}: {} ({}) | {} MiB VRAM | {} CUs",
            gpu.index, gpu.name, gpu.vendor, gpu.vram_mib, gpu.compute_units
        );
        let worker = OpenClWorker::new(gpu)?;
        let t0 = Instant::now();
        let hit = worker.search_batch(prefix, target, &easy_target, 0, 65_536, false)?;
        let dt = t0.elapsed();
        let (nonce, gpu_aff, gpu_proof) =
            hit.ok_or_else(|| anyhow!("GPU self-test did not find a hit in 65536 nonces"))?;
        let cpu = evaluate_candidate_at_height(prefix, target, nonce, 1000);
        if cpu.affinity_mkcal != gpu_aff || cpu.proof_hash != gpu_proof {
            return Err(anyhow!(
                "BIT-EXACT MISMATCH at nonce {nonce}: GPU aff={gpu_aff} vs CPU aff={}, proof match={}",
                cpu.affinity_mkcal,
                cpu.proof_hash == gpu_proof
            ));
        }
        // Benchmark 262,144 ligands with impossible target to measure raw GPU throughput
        let hard_target = [0u8; 32];
        let b0 = Instant::now();
        // Also verify MolHash-V3 bit-exact GPU/CPU match!
        let v3_targets = v3_holo_targets();
        let v3_t = &v3_targets[0];
        let hit3 = worker.search_batch(prefix, v3_t, &easy_target, 0, 65_536, true)?;
        let (n3, ga3, gp3) = hit3.ok_or_else(|| anyhow!("GPU V3 self-test did not find a hit"))?;
        let cpu3 = evaluate_candidate_at_height(prefix, v3_t, n3, V3_ACTIVATION_HEIGHT);
        if cpu3.affinity_mkcal != ga3 || cpu3.proof_hash != gp3 {
            return Err(anyhow!("GPU/CPU V3 mismatch! gpu_aff={ga3} cpu_aff={}", cpu3.affinity_mkcal));
        }
        println!("  PASS MolHash-V3 bit-exact match! nonce={n3} affinity={:.3} kcal/mol", (cpu3.affinity_mkcal as f64)/1000.0);
        let _ = worker.search_batch(prefix, v3_t, &hard_target, 1_000_000, 262_144, true)?;
        let bdt = b0.elapsed().as_secs_f64().max(0.0001);
        let lps = 262_144.0 / bdt;
        println!(
            "  PASS bit-exact match! nonce={nonce} affinity={:.3} kcal/mol ({}) | verify={:?} | bench={:.0} ligands/s",
            (cpu.affinity_mkcal as f64) / 1000.0,
            cpu.formula,
            dt,
            lps
        );
    }
    Ok(())
}

async fn rpc_call(
    client: &reqwest::Client,
    node: &str,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value> {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });
    let resp: serde_json::Value = client
        .post(format!("{}/rpc", node.trim_end_matches('/')))
        .json(&body)
        .send()
        .await?
        .json()
        .await?;
    if let Some(err) = resp.get("error").filter(|v| !v.is_null()) {
        return Err(anyhow!("RPC error: {err}"));
    }
    Ok(resp["result"].clone())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.list_devices {
        match list_opencl_gpus() {
            Ok(gpus) if !gpus.is_empty() => {
                println!("Detected OpenCL GPUs (NVIDIA / AMD / Intel):");
                for g in gpus {
                    println!(
                        "  [GPU #{}] {} | vendor={} | platform={} | {} MiB VRAM | {} CUs",
                        g.index, g.name, g.vendor, g.platform, g.vram_mib, g.compute_units
                    );
                }
            }
            Ok(_) => println!("No OpenCL GPUs detected (CPU backend available)."),
            Err(e) => println!("OpenCL runtime unavailable ({e}); CPU backend available."),
        }
        return Ok(());
    }

    if cli.self_test {
        return run_gpu_self_test(&cli.devices);
    }

    if cli.address.is_empty() {
        return Err(anyhow!("--address cura1... is required for mining"));
    }

    // Initialize GPU workers if Auto or OpenCL
    let mut gpu_workers: Vec<Arc<OpenClWorker>> = Vec::new();
    if cli.backend != BackendArg::Cpu {
        match select_gpus(&cli.devices) {
            Ok(gpus) if !gpus.is_empty() => {
                for g in gpus {
                    match OpenClWorker::new(g.clone()) {
                        Ok(w) => {
                            println!(
                                "[GPU #{}] Initialized OpenCL MolHash-V1 on {} ({}, {} MiB VRAM)",
                                g.index, g.name, g.vendor, g.vram_mib
                            );
                            gpu_workers.push(Arc::new(w));
                        }
                        Err(e) => eprintln!("[GPU #{}] Failed to init {}: {e}", g.index, g.name),
                    }
                }
            }
            Ok(_) => {
                if cli.backend == BackendArg::Opencl {
                    return Err(anyhow!("--backend opencl requested, but no OpenCL GPUs found"));
                }
            }
            Err(e) => {
                if cli.backend == BackendArg::Opencl {
                    return Err(e);
                }
            }
        }
    }

    let use_gpu = !gpu_workers.is_empty();
    let threads = if cli.threads == 0 {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
    } else {
        cli.threads
    };
    if !use_gpu {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build_global()?;
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;

    println!(
        "CuraHash All-in-One Miner v0.4.0 | backend={} | node={} | worker={}.{}",
        if use_gpu {
            format!("OpenCL ({} GPU)", gpu_workers.len())
        } else {
            format!("CPU ({threads} threads)")
        },
        cli.node,
        cli.address,
        cli.worker
    );

    let mut blocks_accepted = 0u64;
    let mut shares_accepted = 0u64;

    if use_gpu {
        // True asynchronous per-GPU mining: each GPU runs in its own OS thread at 100% speed,
        // NEVER waiting for slower GPUs or HTTP round-trips.
        #[derive(Clone)]
        struct ActiveJob {
            work: WorkTemplate,
            prefix: Vec<u8>,
            block_target: [u8; 32],
            active_target: [u8; 32],
            is_pplns: bool,
        }

        let current_job: Arc<std::sync::RwLock<Option<Arc<ActiveJob>>>> =
            Arc::new(std::sync::RwLock::new(None));
        let total_screened = Arc::new(AtomicU64::new(0));
        let per_gpu_screened: Vec<Arc<AtomicU64>> =
            (0..gpu_workers.len()).map(|_| Arc::new(AtomicU64::new(0))).collect();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(Arc<ActiveJob>, MolecularCandidate, bool, usize)>();

        for (idx, w) in gpu_workers.iter().enumerate() {
            let w = Arc::clone(w);
            let job_ref = Arc::clone(&current_job);
            let total_c = Arc::clone(&total_screened);
            let gpu_c = Arc::clone(&per_gpu_screened[idx]);
            let tx_c = tx.clone();
            let batch = cli.batch_size;
            std::thread::Builder::new()
                .name(format!("cura-gpu-{idx}"))
                .spawn(move || {
                    let mut nonce: u64 = rand::thread_rng().gen::<u64>()
                        ^ ((idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                    loop {
                        let job_opt = job_ref.read().ok().and_then(|g| g.clone());
                        let Some(job) = job_opt else {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        };
                        let use_v3 = job.work.header.height >= V3_ACTIVATION_HEIGHT;
                        match w.search_batch(&job.prefix, &job.work.target, &job.active_target, nonce, batch, use_v3) {
                            Ok(Some((hit_nonce, _gpu_aff, _gpu_proof))) => {
                                let cand = evaluate_candidate_at_height(&job.prefix, &job.work.target, hit_nonce, job.work.header.height);
                                let is_block = hash_meets_target(&cand.proof_hash, &job.block_target);
                                let _ = tx_c.send((Arc::clone(&job), cand, is_block, idx));
                            }
                            Ok(None) => {}
                            Err(e) => {
                                eprintln!("[GPU #{idx}] OpenCL error: {e}");
                                std::thread::sleep(Duration::from_millis(200));
                            }
                        }
                        nonce = nonce.wrapping_add(batch as u64);
                        total_c.fetch_add(batch as u64, Ordering::Relaxed);
                        gpu_c.fetch_add(batch as u64, Ordering::Relaxed);
                    }
                })?;
        }

        let poll_client = client.clone();
        let poll_node = cli.node.clone();
        let poll_addr = cli.address.clone();
        let poll_worker = cli.worker.clone();
        let poll_mode = if cli.solo { "solo" } else { "pplns" };
        let poll_total = Arc::clone(&total_screened);
        let poll_job = Arc::clone(&current_job);
        let refresh_notify = Arc::new(tokio::sync::Notify::new());
        let poll_notify = Arc::clone(&refresh_notify);
        tokio::spawn(async move {
            let mut samples: std::collections::VecDeque<(Instant, u64)> = std::collections::VecDeque::new();
            samples.push_back((Instant::now(), poll_total.load(Ordering::Relaxed)));
            let mut cur_lps: f64 = 0.0;
            loop {
                let now_i = Instant::now();
                let cur_cnt = poll_total.load(Ordering::Relaxed);
                samples.push_back((now_i, cur_cnt));
                while samples.len() > 2 {
                    if let Some((t0, _)) = samples.front() {
                        if now_i.duration_since(*t0).as_secs_f64() > 5.0 {
                            samples.pop_front();
                            continue;
                        }
                    }
                    break;
                }
                if let Some(&(t0, c0)) = samples.front() {
                    let dt = now_i.duration_since(t0).as_secs_f64();
                    if dt >= 0.5 && cur_cnt >= c0 {
                        cur_lps = ((cur_cnt - c0) as f64) / dt;
                    }
                }
                match rpc_call(
                    &poll_client,
                    &poll_node,
                    "getwork",
                    serde_json::json!({ "address": poll_addr, "worker": poll_worker, "mode": poll_mode, "hashrate_lps": cur_lps }),
                )
                .await
                {
                    Ok(v) => {
                        if let Ok(work) = serde_json::from_value::<WorkTemplate>(v) {
                            let prefix = work.header.pow_prefix();
                            let block_target = difficulty_to_target(work.header.difficulty);
                            let share_target = difficulty_to_target(work.share_difficulty);
                            let is_pplns = work.pool_mode.eq_ignore_ascii_case("pplns");
                            let active_target = if is_pplns { share_target } else { block_target };
                            let aj = Arc::new(ActiveJob {
                                work,
                                prefix,
                                block_target,
                                active_target,
                                is_pplns,
                            });
                            if let Ok(mut g) = poll_job.write() {
                                *g = Some(aj);
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("[miner] waiting for node ({e})...");
                    }
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(400)) => {}
                    _ = poll_notify.notified() => {}
                }
            }
        });

        let mut last_log = Instant::now();
        let mut last_total: u64 = 0;
        let mut last_per_gpu: Vec<u64> = vec![0; gpu_workers.len()];
        let mut current_rate: f64 = 0.0;
        let mut last_solved_height: u64 = 0;
        let mut tick = tokio::time::interval(Duration::from_secs(10));
        loop {
            tokio::select! {
                Some((job, cand, is_block, gpu_idx)) = rx.recv() => {
                    // Drop stale queued solutions immediately without spamming the node
                    let cur_h = current_job
                        .read()
                        .ok()
                        .and_then(|g| g.as_ref().map(|j| j.work.header.height))
                        .unwrap_or(0);
                    if job.work.header.height < cur_h || (is_block && job.work.header.height <= last_solved_height) {
                        continue;
                    }
                    let now_total = total_screened.load(Ordering::Relaxed);
                    let dt = last_log.elapsed().as_secs_f64().max(0.1);
                    let instant_rate = ((now_total.saturating_sub(last_total)) as f64) / dt;
                    if instant_rate > 0.0 {
                        current_rate = instant_rate;
                    }
                    let mut header = job.work.header.clone();
                    header.nonce = cand.nonce;
                    header.affinity_mkcal = cand.affinity_mkcal;
                    header.ligand_hash = cand.ligand_hash;
                    let block = Block {
                        header,
                        coinbase_payouts: job.work.coinbase_payouts.clone(),
                        transactions: job.work.transactions.clone(),
                        candidate: Some(cand.clone()),
                    };
                    if job.is_pplns {
                        match rpc_call(
                            &client,
                            &cli.node,
                            "submitshare",
                            serde_json::json!({
                                "address": cli.address,
                                "worker": cli.worker,
                                "hashrate_lps": current_rate,
                                "block": block,
                            }),
                        ).await {
                            Ok(res) => {
                                if res["share_accepted"].as_bool().unwrap_or(false) {
                                    shares_accepted += 1;
                                }
                                let blk_ok = res["block_accepted"].as_bool().unwrap_or(false);
                                if blk_ok {
                                    blocks_accepted += 1;
                                    refresh_notify.notify_one();
                                }
                                println!(
                                    "[PPLNS][GPU #{gpu_idx}] height=#{} | {:.2}M ligands/s | share={} block={} | {} | affinity={:.3} kcal/mol | shares={} blocks={}",
                                    job.work.header.height,
                                    current_rate / 1e6,
                                    res["share_accepted"],
                                    blk_ok,
                                    cand.formula,
                                    (cand.affinity_mkcal as f64) / 1000.0,
                                    shares_accepted,
                                    blocks_accepted,
                                );
                            }
                            Err(e) => { let es = e.to_string(); if es.contains("stale") || es.contains("bad height") { refresh_notify.notify_one(); } else { eprintln!("[miner][GPU #{gpu_idx}] submitshare error: {e}"); } },
                        }
                    } else if is_block {
                        match rpc_call(
                            &client,
                            &cli.node,
                            "submitblock",
                            serde_json::json!({
                                "worker": cli.worker,
                                "hashrate_lps": current_rate,
                                "block": block,
                            }),
                        ).await {
                            Ok(_) => {
                                last_solved_height = last_solved_height.max(job.work.header.height);
                                blocks_accepted += 1;
                                refresh_notify.notify_one();
                                println!(
                                    "[SOLO][GPU #{gpu_idx}] BLOCK #{} ACCEPTED! | {:.2}M ligands/s | {} | affinity={:.3} kcal/mol",
                                    job.work.header.height,
                                    current_rate / 1e6,
                                    cand.formula,
                                    (cand.affinity_mkcal as f64) / 1000.0,
                                );
                            }
                            Err(e) => {
                                let es = e.to_string();
                                if es.contains("bad height") || es.contains("stale") || es.contains("prev_hash") {
                                    last_solved_height = last_solved_height.max(job.work.header.height);
                                    refresh_notify.notify_one();
                                } else {
                                    eprintln!("[miner][GPU #{gpu_idx}] submitblock error: {e}");
                                }
                            }
                        }
                    }
                }
                _ = tick.tick() => {
                    let dt = last_log.elapsed().as_secs_f64().max(0.1);
                    let now_total = total_screened.load(Ordering::Relaxed);
                    let rate = ((now_total.saturating_sub(last_total)) as f64) / dt;
                    current_rate = rate;
                    last_total = now_total;
                    let mut parts = Vec::new();
                    for (i, gc) in per_gpu_screened.iter().enumerate() {
                        let v = gc.load(Ordering::Relaxed);
                        let gr = ((v.saturating_sub(last_per_gpu[i])) as f64) / dt;
                        last_per_gpu[i] = v;
                        parts.push(format!("GPU#{i}={:.2}M/s", gr / 1e6));
                    }
                    last_log = Instant::now();
                    if let Some(j) = current_job.read().ok().and_then(|g| g.clone()) {
                        println!(
                            "[screening] height=#{} target={} diff={} share_diff={} | total={:.2}M ligands/s ({})",
                            j.work.header.height,
                            j.work.target.target_id,
                            j.work.header.difficulty,
                            j.work.share_difficulty,
                            rate / 1e6,
                            parts.join(", ")
                        );
                    }
                }
            }
        }
    }

    loop {
        let work_val = match rpc_call(
            &client,
            &cli.node,
            "getwork",
            serde_json::json!({ "address": cli.address, "worker": cli.worker, "mode": if cli.solo { "solo" } else { "pplns" } }),
        )
        .await
        {
            Ok(v) => v,
            Err(e) => {
                eprintln!("[miner] waiting for node ({e})...");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };

        let work: WorkTemplate = serde_json::from_value(work_val)?;
        let prefix = work.header.pow_prefix();
        let block_target = difficulty_to_target(work.header.difficulty);
        let share_target = difficulty_to_target(work.share_difficulty);
        let is_pplns = work.pool_mode.eq_ignore_ascii_case("pplns");
        let active_target = if is_pplns { share_target } else { block_target };

        let start_nonce: u64 = rand::thread_rng().gen();
        let t0 = Instant::now();

        let (winner, screened): (Option<(MolecularCandidate, bool)>, u64) = if use_gpu {
            let batch = cli.batch_size;
            let n_gpus = gpu_workers.len() as u64;
            let hit: Option<(MolecularCandidate, bool)> = gpu_workers
                .par_iter()
                .enumerate()
                .find_map_any(|(idx, w)| {
                    let nonce0 = start_nonce.wrapping_add((idx as u64) * (batch as u64));
                    let use_v3 = work.header.height >= V3_ACTIVATION_HEIGHT;
                    match w.search_batch(&prefix, &work.target, &active_target, nonce0, batch, use_v3) {
                        Ok(Some((nonce, _gpu_aff, _gpu_proof))) => {
                            // Consensus-safe CPU re-verification (< 0.05 ms)
                            let cand = evaluate_candidate_at_height(&prefix, &work.target, nonce, work.header.height);
                            let is_block = hash_meets_target(&cand.proof_hash, &block_target);
                            Some((cand, is_block))
                        }
                        _ => None,
                    }
                });
            (hit, n_gpus * (batch as u64))
        } else {
            let found_flag = Arc::new(AtomicBool::new(false));
            let eval_count = Arc::new(AtomicU64::new(0));
            let best_aff = Arc::new(AtomicI32::new(0));
            let min_aff = work.target.min_affinity_mkcal;
            let batch_size: u64 = 25_000;
            let hit = (0..batch_size).into_par_iter().find_map_any(|i| {
                if found_flag.load(Ordering::Relaxed) {
                    return None;
                }
                let nonce = start_nonce.wrapping_add(i);
                let cand = evaluate_candidate_at_height(&prefix, &work.target, nonce, work.header.height);
                eval_count.fetch_add(1, Ordering::Relaxed);
                let prev = best_aff.load(Ordering::Relaxed);
                if prev == 0 || cand.affinity_mkcal < prev {
                    best_aff.store(cand.affinity_mkcal, Ordering::Relaxed);
                }
                if cand.affinity_mkcal <= min_aff {
                    let is_block = hash_meets_target(&cand.proof_hash, &block_target);
                    let is_share = is_pplns && hash_meets_target(&cand.proof_hash, &share_target);
                    if is_block || is_share {
                        found_flag.store(true, Ordering::Relaxed);
                        return Some((cand, is_block));
                    }
                }
                None
            });
            (hit, eval_count.load(Ordering::Relaxed))
        };

        let dt = t0.elapsed().as_secs_f64().max(0.0001);
        let rate = (screened as f64) / dt;

        if let Some((cand, is_block)) = winner {
            let mut header = work.header.clone();
            header.nonce = cand.nonce;
            header.affinity_mkcal = cand.affinity_mkcal;
            header.ligand_hash = cand.ligand_hash;
            let block = Block {
                header,
                coinbase_payouts: work.coinbase_payouts,
                transactions: work.transactions,
                candidate: Some(cand.clone()),
            };

            if is_pplns {
                match rpc_call(
                    &client,
                    &cli.node,
                    "submitshare",
                    serde_json::json!({
                        "address": cli.address,
                        "worker": cli.worker,
                        "hashrate_lps": rate,
                        "block": block,
                    }),
                )
                .await
                {
                    Ok(res) => {
                        shares_accepted += 1;
                        let blk_ok = res["block_accepted"].as_bool().unwrap_or(false);
                        if blk_ok {
                            blocks_accepted += 1;
                        }
                        println!(
                            "[PPLNS] height=#{} | {:.0} ligands/s | share={} block={} | {} | affinity={:.3} kcal/mol | shares={} blocks={}",
                            work.header.height,
                            rate,
                            res["share_accepted"],
                            blk_ok,
                            cand.formula,
                            (cand.affinity_mkcal as f64) / 1000.0,
                            shares_accepted,
                            blocks_accepted,
                        );
                    }
                    Err(e) => eprintln!("[PPLNS] share rejected: {e}"),
                }
            } else if is_block {
                match rpc_call(
                    &client,
                    &cli.node,
                    "submitblock",
                    serde_json::json!({
                        "worker": cli.worker,
                        "hashrate_lps": rate,
                        "block": block,
                    }),
                )
                .await
                {
                    Ok(_) => {
                        blocks_accepted += 1;
                        println!(
                            "[SOLO BLOCK ACCEPTED] height=#{} | {:.0} ligands/s | target={} | {} | affinity={:.3} kcal/mol | blocks={}",
                            work.header.height,
                            rate,
                            cand.target_id,
                            cand.formula,
                            (cand.affinity_mkcal as f64) / 1000.0,
                            blocks_accepted,
                        );
                    }
                    Err(e) => eprintln!("[SOLO] block rejected: {e}"),
                }
            }

            if cli.max_blocks > 0 && blocks_accepted >= cli.max_blocks {
                println!("Reached --max-blocks={}, exiting cleanly.", cli.max_blocks);
                break;
            }
        } else {
            println!(
                "[screening] height=#{} target={} diff={} | {:.0} ligands/s",
                work.header.height, work.target.target_id, work.header.difficulty, rate
            );
        }
    }
    Ok(())
}
