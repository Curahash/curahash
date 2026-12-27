//! CuraHash (CURA) MolHash-V1 Proof-of-Useful-Work Miner.
//! Works directly against any equal-peer `cura-node` in either Solo or built-in PPLNS Pool mode.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use clap::Parser;
use cura_core::{Block, BlockHeader, PayoutOutput, Transaction};
use cura_pouw::{difficulty_to_target, evaluate_candidate, hash_meets_target, MolecularCandidate, ProteinTarget};
use rand::Rng;
use rayon::prelude::*;
use serde::Deserialize;

#[derive(Parser)]
#[command(name = "cura-miner", about = "CuraHash (CURA) MolHash-V1 Useful-Work Miner")]
struct Cli {
    /// Node/Pool HTTP RPC URL
    #[arg(long, default_value = "http://127.0.0.1:8352")]
    node: String,
    /// Payout address (cura1...)
    #[arg(long)]
    address: String,
    /// Worker name reported to the node's built-in pool
    #[arg(long, default_value = "rig1")]
    worker: String,
    /// Number of CPU worker threads (0 = all logical cores)
    #[arg(long, default_value_t = 0)]
    threads: usize,
    /// Stop after finding N blocks (0 = run forever)
    #[arg(long, default_value_t = 0)]
    max_blocks: u64,
}

#[derive(Debug, Deserialize)]
struct WorkTemplate {
    header: BlockHeader,
    transactions: Vec<Transaction>,
    coinbase_payouts: Vec<PayoutOutput>,
    target: ProteinTarget,
    share_difficulty: u64,
    pool_mode: String,
}

async fn rpc_call(client: &reqwest::Client, node: &str, method: &str, params: serde_json::Value) -> Result<serde_json::Value> {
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
    let threads = if cli.threads == 0 {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
    } else {
        cli.threads
    };
    rayon::ThreadPoolBuilder::new().num_threads(threads).build_global()?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;

    println!(
        "CuraHash Miner v0.1.0 | MolHash-V1 | threads={threads} | node={} | worker={}.{}",
        cli.node, cli.address, cli.worker
    );

    let mut blocks_accepted = 0u64;
    let mut shares_accepted = 0u64;

    loop {
        let work_val = match rpc_call(
            &client,
            &cli.node,
            "getwork",
            serde_json::json!({ "address": cli.address }),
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
        let min_aff = work.target.min_affinity_mkcal;
        let is_pplns = work.pool_mode.eq_ignore_ascii_case("pplns");

        let found_flag = Arc::new(AtomicBool::new(false));
        let eval_count = Arc::new(AtomicU64::new(0));
        let best_aff = Arc::new(AtomicI32::new(0));
        let start_nonce: u64 = rand::thread_rng().gen();
        let t0 = Instant::now();

        // Screen a batch of 25,000 ligands per round before refreshing tip template
        let batch_size: u64 = 25_000;
        let winner: Option<(MolecularCandidate, bool)> = (0..batch_size)
            .into_par_iter()
            .find_map_any(|i| {
                if found_flag.load(Ordering::Relaxed) {
                    return None;
                }
                let nonce = start_nonce.wrapping_add(i);
                let cand = evaluate_candidate(&prefix, &work.target, nonce);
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

        let dt = t0.elapsed().as_secs_f64().max(0.001);
        let screened = eval_count.load(Ordering::Relaxed);
        let rate = (screened as f64) / dt;
        let best = (best_aff.load(Ordering::Relaxed) as f64) / 1000.0;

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
                            "[PPLNS] height=#{} | {:.0} ligands/s | share={} block={} | {} | affinity={:.3} kcal/mol | total_shares={} total_blocks={}",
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
                "[screening] height=#{} target={} diff={} | {:.0} ligands/s | best={:.3} kcal/mol",
                work.header.height, work.target.target_id, work.header.difficulty, rate, best
            );
        }
    }
    Ok(())
}
