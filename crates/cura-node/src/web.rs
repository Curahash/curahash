//! JSON-RPC API, Pool Operator REST API, and built-in CuraHash Project Website + Live Explorer.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::DefaultBodyLimit;
use axum::{
    extract::{Path as AxumPath, State},
    http::header,
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use cura_core::{
    block_reward_mol, format_cura, validate_address, Block, Transaction, INITIAL_SUPPLY_CAP_CURA,
    MOL_PER_CURA,
};
use cura_pouw::{difficulty_to_target, evaluate_candidate_at_height, hash_meets_target, season_info_for_height, SEASON_PERIOD_BLOCKS, SEASON_ROTATION_HEIGHT, V3_ACTIVATION_HEIGHT};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::chain::Chain;
use crate::p2p::{P2pHub, P2pMsg};
use crate::pool::BuiltinPool;

pub struct AppState {
    pub chain: Arc<RwLock<Chain>>,
    pub p2p: Arc<P2pHub>,
    pub pool: Arc<RwLock<BuiltinPool>>,
}

#[derive(Debug, Deserialize)]
pub struct RpcRequest {
    pub id: Option<serde_json::Value>,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct RpcResponse {
    pub jsonrpc: &'static str,
    pub id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(index_html))
        .route("/pool", get(pool_page))
        .route("/miner", get(miner_page))
        .route("/blocks", get(blocks_page))
        .route("/i18n.js", get(i18n_js))
        .route("/theme.css", get(theme_css))
        .route("/explorer", get(explorer_page))
        .route("/science", get(science_page))
        .route("/research-observatory", get(observatory_page))
        .route("/wallet", get(wallet_page))
        .route("/logo.svg", get(serve_logo_svg))
        .route("/downloads/curahash-linux-x86_64.tar.gz", get(serve_miner_linux))
        .route("/downloads/SHA256SUMS.txt", get(serve_sha256sums))
        // Exchange-Ready REST APIs (deposits, withdrawals, tx confirmations, address validation)
        .route("/api/tx/:hash", get(api_tx_by_hash))
        .route("/api/txs/recent", get(api_txs_recent))
        .route("/api/block/:id", get(api_block_by_id))
        .route("/api/address/:address/txs", get(api_address_txs))
        .route("/api/address/validate/:address", get(api_address_validate))
        .route("/api/lab/validate-pdb", post(api_lab_validate_pdb))
        .route("/api/contact", post(api_contact))
        .route("/inbox", get(inbox_page))
        .route("/api/inbox", get(api_inbox_list))
        .route("/api/inbox/action", post(api_inbox_action))
        .route("/api/pool/hashrate-history", get(api_pool_hashrate_history))
        .route("/api/visits", get(api_visits))
        .route("/rpc", post(handle_rpc))
        .route("/api/account/:address", get(api_account))
        .route("/api/testnet/rewards", get(api_testnet_rewards))
        .route("/api/testnet/rewards.csv", get(api_testnet_rewards_csv))
        .route("/api/certified", get(api_certified))
        .route("/api/certified.sdf", get(api_certified_multi_sdf))
        .route("/api/certified/bundle.json", get(api_certified_fair_bundle))
        .route("/api/certified/:file", get(api_certified_sdf))
        .route("/api/validations/:file", get(api_validation_file))
        // Pool Operator & Explorer public REST API
        .route("/api/info", get(api_info))
        .route("/api/network/stats", get(api_network_stats))
        .route("/api/treasury", get(api_treasury))
        .route("/api/blocks", get(api_blocks))
        .route("/api/campaigns", get(api_campaigns))
        .route("/api/discoveries", get(api_discoveries))
        .route("/api/discoveries.csv", get(api_discoveries_csv))
        .route("/api/pool/stats", get(api_pool_stats))
        .route("/api/pool/workers", get(api_pool_workers))
        .route("/api/pool/miner/:address", get(api_pool_miner))
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .with_state(state)
}

fn sanitize_worker_name(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
        .take(48)
        .collect();
    if cleaned.is_empty() { fallback.to_string() } else { cleaned }
}

async fn handle_rpc(
    State(st): State<Arc<AppState>>,
    Json(req): Json<RpcRequest>,
) -> Json<RpcResponse> {
    let id = req.id.unwrap_or(serde_json::json!(1));
    let res = dispatch_rpc(&st, &req.method, req.params).await;
    match res {
        Ok(v) => Json(RpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(v),
            error: None,
        }),
        Err(e) => Json(RpcResponse {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(e.to_string()),
        }),
    }
}

async fn dispatch_rpc(
    st: &AppState,
    method: &str,
    params: serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    match method {
        "getinfo" => {
            let c = st.chain.read().await;
            let peers = st.p2p.peer_count().await;
    let (net_nodes, net_workers, net_miners, net_hr, _) = st.p2p.network_summary().await;
            let pool = st.pool.read().await.stats();
            Ok(serde_json::json!({
                "name": "CuraHash",
                "ticker": "CURA",
                "algorithm": if c.height() >= V3_ACTIVATION_HEIGHT { "MolHash-V3 (68.7B)" } else { "MolHash-V2 (1.07B)" },
                "active_season": season_info_for_height(c.height()).1,
                "season_code": season_info_for_height(c.height()).0,
                "next_season": season_info_for_height(c.height()).2,
                "season_blocks_remaining": season_info_for_height(c.height()).3,
                "season_period_blocks": SEASON_PERIOD_BLOCKS,
                "season_rotation_height": SEASON_ROTATION_HEIGHT,
                "testnet": c.testnet,
                "height": c.height(),
                "tip_hash": c.tip().block_hash_hex(),
                "difficulty": c.next_difficulty(),
                "block_reward_mol": block_reward_mol(c.height() + 1),
                "block_reward": format_cura(block_reward_mol(c.height() + 1)),
                "total_minted_mol": c.state.total_minted_mol,
                "total_burned_mol": c.state.total_burned_mol,
                "supply_cap_cura": INITIAL_SUPPLY_CAP_CURA,
                "mempool_size": c.mempool.len(),
                "peers": peers,
        "network": {
            "total_nodes": net_nodes,
            "total_workers": net_workers,
            "total_miners": net_miners,
            "total_hashrate_lps": net_hr,
        },
                "campaigns": c.state.campaigns.len(),
                "discoveries_count": c.discoveries.len(),
                "pool": pool,
            }))
        }
        "getpeers" => {
            let (connected, known) = st.p2p.list_peers().await;
            Ok(serde_json::json!({ "connected": connected, "known": known }))
        }
        "getblock" => {
            let height = params["height"].as_u64().unwrap_or(0) as usize;
            let c = st.chain.read().await;
            let b = c
                .blocks
                .get(height)
                .ok_or_else(|| anyhow::anyhow!("block {height} not found"))?;
            Ok(serde_json::to_value(b)?)
        }
        "getblockhash" => {
            let height = params["height"].as_u64().unwrap_or(0) as usize;
            let c = st.chain.read().await;
            let b = c
                .blocks
                .get(height)
                .ok_or_else(|| anyhow::anyhow!("block {height} not found"))?;
            Ok(serde_json::json!(b.header.block_hash_hex()))
        }
        "getaccount" | "getbalance" => {
            let addr = params["address"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing address"))?;
            let c = st.chain.read().await;
            let bal = c.state.balance_of(addr);
            let nonce = c.state.nonce_of(addr);
            Ok(serde_json::json!({
                "address": addr,
                "balance_mol": bal,
                "balance_cura": format_cura(bal),
                "nonce": nonce,
            }))
        }
        "sendrawtransaction" | "sendtx" => {
            let tx: Transaction = serde_json::from_value(params["tx"].clone())?;
            let (txid, is_new) = {
                let mut c = st.chain.write().await;
                c.add_tx(tx.clone())?
            };
            if is_new {
                st.p2p.broadcast(P2pMsg::NewTx { tx });
            }
            Ok(serde_json::json!({ "txid": txid }))
        }
        "getcampaigns" => {
            let c = st.chain.read().await;
            let list: Vec<_> = c.state.campaigns.values().cloned().collect();
            Ok(serde_json::to_value(list)?)
        }
        "getcandidates" => {
            let c = st.chain.read().await;
            let list: Vec<_> = c.discoveries.iter().rev().take(100).cloned().collect();
            Ok(serde_json::to_value(list)?)
        }
        "getpoolstats" => {
            let stats = st.pool.read().await.stats();
            Ok(serde_json::to_value(stats)?)
        }
        "getwork" => {
            let miner_address = params["address"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing miner address"))?;
            let worker_owned = sanitize_worker_name(params["worker"].as_str().unwrap_or("worker"), "worker");
            let worker = worker_owned.as_str();
            validate_address(miner_address)?;
            let req_mode = params["mode"].as_str().unwrap_or("");
            let (payouts, pool_mode) = {
                let p = st.pool.read().await;
                if req_mode.eq_ignore_ascii_case("solo") || p.mode == crate::PoolMode::Solo {
                    (vec![], crate::PoolMode::Solo)
                } else {
                    (p.pplns_weights(), p.mode)
                }
            };
            let (header, txs, final_payouts, target) = {
                let c = st.chain.read().await;
                let (header, txs, final_payouts, target_id) =
                    c.build_template(miner_address, payouts, now_secs());
                let target = c
                    .state
                    .target_for_height(&target_id, header.height)
                    .ok_or_else(|| anyhow::anyhow!("unknown target"))?;
                (header, txs, final_payouts, target)
            };
            let share_diff = {
                let mut p = st.pool.write().await;
                let mode_str = if pool_mode == crate::PoolMode::Solo { "solo" } else { "pplns" };
                let rep_lps = params["hashrate_lps"].as_f64().unwrap_or(0.0);
                p.record_worker_heartbeat(miner_address, worker, mode_str, rep_lps);
                p.register_template(header.merkle_root, final_payouts.clone());
                p.worker_share_difficulty(miner_address, worker, header.difficulty)
            };
            Ok(serde_json::json!({
                "header": header,
                "transactions": txs,
                "coinbase_payouts": final_payouts,
                "target": target,
                "share_difficulty": share_diff.min(header.difficulty),
                "pool_mode": pool_mode,
            }))
        }
        "submitshare" => {
            let address = params["address"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing address"))?;
            validate_address(address)?;
            let worker_owned = sanitize_worker_name(params["worker"].as_str().unwrap_or("worker"), "worker");
            let worker = worker_owned.as_str();
            let reported_lps = params["hashrate_lps"].as_f64().unwrap_or(0.0);
            let mut block: Block = serde_json::from_value(params["block"].clone())?;

            if block.header.miner_address != address {
                st.pool.write().await.record_reject(address, worker);
                return Err(anyhow::anyhow!("address does not match block header miner_address"));
            }
            if !st.pool.read().await.is_valid_pool_template(&block.header.merkle_root, &block.coinbase_payouts) {
                st.pool.write().await.record_reject(address, worker);
                return Err(anyhow::anyhow!("invalid or tampered pool coinbase template"));
            }

            let share_diff = st
                .pool
                .read()
                .await
                .worker_accept_difficulty(address, worker, block.header.difficulty);
            let (is_valid_share, is_valid_block, cand, net_diff) = {
                let c = st.chain.read().await;
                if block.header.height != c.height() + 1 || block.header.prev_hash != c.tip().block_hash() {
                    // Normal stale share right after a new block is found: do not penalize as invalid reject
                    return Err(anyhow::anyhow!("stale work"));
                }
                let tgt = c
                    .state
                    .target_for_height(&block.header.target_id, block.header.height)
                    .ok_or_else(|| anyhow::anyhow!("unknown target"))?;
                let cand = evaluate_candidate_at_height(&block.header.pow_prefix(), &tgt, block.header.nonce, block.header.height);
                let ok_aff = cand.affinity_mkcal <= tgt.min_affinity_mkcal;
                let ok_share = ok_aff && hash_meets_target(&cand.proof_hash, &difficulty_to_target(share_diff.min(block.header.difficulty)));
                let ok_block = ok_aff && hash_meets_target(&cand.proof_hash, &difficulty_to_target(block.header.difficulty));
                (ok_share, ok_block, cand, c.next_difficulty())
            };

            if !is_valid_share {
                st.pool.write().await.record_reject(address, worker);
                if block.header.height >= V3_ACTIVATION_HEIGHT {
                    return Err(anyhow::anyhow!("Invalid MolHash-V3 share (block >= #1360) — please upgrade cura-miner to v1.1.0: https://github.com/Curahash/curahash/releases/tag/v1.1.0"));
                }
                return Err(anyhow::anyhow!("share below difficulty or affinity threshold"));
            }

            if let Err(reason) = st.pool.write().await.record_share(
                address,
                worker,
                block.header.prev_hash,
                block.header.nonce,
                &block.header.target_id,
                share_diff,
                cand.affinity_mkcal,
                reported_lps,
                net_diff,
            ) {
                return Err(anyhow::anyhow!(reason));
            }

            let mut block_accepted = false;
            if is_valid_block {
                block.header.affinity_mkcal = cand.affinity_mkcal;
                block.header.ligand_hash = cand.ligand_hash;
                block.candidate = Some(cand.clone());
                let mut c = st.chain.write().await;
                match c.accept_block(block.clone()) { Err(e) => { tracing::warn!("pool accept_block rejected height={}: {e}", block.header.height); } Ok(_) => {
                    block_accepted = true;
                    st.pool.write().await.blocks_found += 1;
                    st.p2p.broadcast(P2pMsg::NewBlock { block });
                } }
            }

            Ok(serde_json::json!({
                "share_accepted": true,
                "block_accepted": block_accepted,
                "affinity_kcal": (cand.affinity_mkcal as f64) / 1000.0,
                "formula": cand.formula,
            }))
        }
        "submitblock" => {
            let block: Block = serde_json::from_value(params["block"].clone())?;
            let worker_owned = sanitize_worker_name(params["worker"].as_str().unwrap_or("solo"), "solo");
            let worker = worker_owned.as_str();
            let reported_lps = params["hashrate_lps"].as_f64().unwrap_or(0.0);
            validate_address(&block.header.miner_address)?;
            st.pool.write().await.record_worker_heartbeat(&block.header.miner_address, worker, "solo", reported_lps);
            let cand = {
                let mut c = st.chain.write().await;
                c.accept_block(block.clone())?
            };
            {
                // SOLO blocks pay 100% directly to the finder and must NEVER inject shares into the PPLNS window.
                let mut pool = st.pool.write().await;
                pool.blocks_found += 1;
                let key = format!("{}.{worker}", block.header.miner_address);
                if let Some(w) = pool.workers.get_mut(&key) {
                    if w.best_affinity_mkcal == 0 || cand.affinity_mkcal < w.best_affinity_mkcal {
                        w.best_affinity_mkcal = cand.affinity_mkcal;
                    }
                }
            }
            let hash = block.header.block_hash_hex();
            let height = block.header.height;
            st.p2p.broadcast(P2pMsg::NewBlock { block });
            Ok(serde_json::json!({
                "accepted": true,
                "height": height,
                "block_hash": hash,
                "affinity_kcal": (cand.affinity_mkcal as f64) / 1000.0,
                "formula": cand.formula,
            }))
        }
        other => Err(anyhow::anyhow!("unknown RPC method: {other}")),
    }
}

async fn api_treasury(State(st): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let (fee_addr, fee_bps) = {
        let p = st.pool.read().await;
        (p.fee_address.clone(), p.fee_bps)
    };
    let (bal_mol, testnet) = {
        let c = st.chain.read().await;
        let b = c.state.accounts.get(&fee_addr).map(|a| a.balance_mol).unwrap_or(0);
        (b, c.testnet)
    };
    let bal_cura = (bal_mol as f64) / (MOL_PER_CURA as f64);
    let goal_cura = 50_000.0_f64;
    let pct = (bal_cura * 100.0 / goal_cura).min(100.0);
    Json(serde_json::json!({
        "model": "Option A — 100% Fair-Launch (0% Premine) · 2% Official Pool Fee -> Public Exchange Listing Treasury",
        "address": fee_addr,
        "fee_pct": (fee_bps as f64) / 100.0,
        "balance_mol": bal_mol,
        "balance_cura": bal_cura,
        "goal_cura": goal_cura,
        "progress_pct": pct,
        "unit": if testnet { "tCURA" } else { "CURA" },
        "testnet": testnet,
    }))
}

static HASHRATE_HIST: std::sync::OnceLock<std::sync::Mutex<std::collections::VecDeque<(u64, f64, f64)>>> = std::sync::OnceLock::new();

fn record_hashrate_sample(pool_hr: f64, net_hr: f64) {
    if pool_hr <= 0.0 && net_hr <= 0.0 { return; }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let hist = HASHRATE_HIST.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::with_capacity(2880)));
    if let Ok(mut q) = hist.lock() {
        if let Some(last) = q.back() {
            if now.saturating_sub(last.0) < 30 {
                return;
            }
        }
        q.push_back((now, pool_hr, net_hr));
        while q.len() > 2880 {
            q.pop_front();
        }
    }
}

async fn api_pool_hashrate_history() -> Json<serde_json::Value> {
    let hist = HASHRATE_HIST.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::with_capacity(2880)));
    let pts: Vec<serde_json::Value> = if let Ok(q) = hist.lock() {
        q.iter().map(|(t, p, n)| serde_json::json!({ "t": t, "pool": p, "net": n })).collect()
    } else {
        vec![]
    };
    Json(serde_json::json!({ "points": pts }))
}

async fn api_network_stats(State(st): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let (total_nodes, total_workers, total_miners, total_hashrate_lps, nodes) = st.p2p.network_summary().await;
    let pool_hr = nodes.first().map(|n| n.pool_hashrate_lps).unwrap_or(total_hashrate_lps);
    record_hashrate_sample(pool_hr, total_hashrate_lps);
    Json(serde_json::json!({
        "total_nodes": total_nodes,
        "total_workers": total_workers,
        "total_miners": total_miners,
        "total_hashrate_lps": total_hashrate_lps,
        "nodes": nodes,
    }))
}

async fn api_info(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let val = dispatch_rpc(&st, "getinfo", serde_json::json!({}))
        .await
        .unwrap_or_else(|e| serde_json::json!({ "error": e.to_string() }));
    Json(val)
}

async fn api_blocks(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let c = st.chain.read().await;
    let recent: Vec<_> = c
        .blocks
        .iter()
        .rev()
        .take(25)
        .map(|b| {
            serde_json::json!({
                "height": b.header.height,
                "hash": b.header.block_hash_hex(),
                "timestamp": b.header.timestamp,
                "difficulty": b.header.difficulty,
                "target_id": b.header.target_id,
                "miner": b.header.miner_address,
                "tx_count": b.transactions.len(),
                "payouts": b.coinbase_payouts.len(),
                "reward_cura": (block_reward_mol(b.header.height) as f64) / (MOL_PER_CURA as f64),
                "affinity_kcal": (b.header.affinity_mkcal as f64) / 1000.0,
                "formula": b.candidate.as_ref().map(|x| x.formula.clone()).unwrap_or_default(),
            })
        })
        .collect();
    let mut total_pplns: u64 = 0;
    let mut total_solo: u64 = 0;
    let mut last_pplns = serde_json::Value::Null;
    let mut last_solo = serde_json::Value::Null;
    for b in c.blocks.iter().skip(1) {
        if b.coinbase_payouts.len() > 1 {
            total_pplns += 1;
            last_pplns = serde_json::json!({ "height": b.header.height, "target_id": b.header.target_id });
        } else {
            total_solo += 1;
            last_solo = serde_json::json!({ "height": b.header.height, "target_id": b.header.target_id });
        }
    }
    Json(serde_json::json!({
        "blocks": recent,
        "total_blocks": total_pplns + total_solo,
        "total_pplns": total_pplns,
        "total_solo": total_solo,
        "last_pplns": last_pplns,
        "last_solo": last_solo,
    }))
}

async fn api_campaigns(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let c = st.chain.read().await;
    let list: Vec<_> = c
        .state
        .campaigns
        .values()
        .map(|cs| {
            serde_json::json!({
                "target_id": cs.target.target_id,
                "name": cs.target.name,
                "disease": cs.target.disease,
                "pdb": cs.target.pdb_reference,
                "min_affinity_kcal": (cs.target.min_affinity_mkcal as f64) / 1000.0,
                "sponsor": cs.sponsor,
                "bonus_pool_cura": (cs.bonus_pool_mol as f64) / (MOL_PER_CURA as f64),
                "burned_cura": (cs.burned_mol as f64) / (MOL_PER_CURA as f64),
                "votes_cura": (cs.votes_mol as f64) / (MOL_PER_CURA as f64),
                "candidates_found": cs.candidates_found,
                "best_affinity_kcal": (cs.best_affinity_mkcal as f64) / 1000.0,
                "best_formula": cs.best_formula,
            })
        })
        .collect();
    Json(serde_json::json!({ "campaigns": list }))
}

async fn api_discoveries(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let c = st.chain.read().await;
    let mut best: Vec<_> = c.discoveries.iter().cloned().collect();
    best.sort_by_key(|d| d.affinity_mkcal);
    best.truncate(100);
    Json(serde_json::json!({ "discoveries": best }))
}

async fn api_discoveries_csv(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let c = st.chain.read().await;
    let mut best: Vec<_> = c.discoveries.iter().cloned().collect();
    best.sort_by_key(|d| d.affinity_mkcal);
    let mut csv = String::from("target_id,formula,affinity_kcal_mol,mw_da,heavy_atoms,hbd,hba,rot_bonds,lipinski_pass,nonce,ligand_hash\n");
    for d in best.iter().take(500) {
        csv.push_str(&format!(
            "{},{},{:.3},{},{},{},{},{},{},{},{}\n",
            d.target_id,
            d.formula,
            (d.affinity_mkcal as f64) / 1000.0,
            d.molecular_weight_da,
            d.heavy_atoms,
            d.hbond_donors,
            d.hbond_acceptors,
            d.rotatable_bonds,
            d.lipinski_pass,
            d.nonce,
            hex::encode(d.ligand_hash),
        ));
    }
    (
        [(header::CONTENT_TYPE, "text/csv; charset=utf-8")],
        csv,
    )
}

async fn api_pool_stats(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let stats = st.pool.read().await.stats();
    Json(stats)
}

async fn api_pool_workers(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let mut solo_blocks: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    {
        let c = st.chain.read().await;
        for b in &c.blocks {
            if b.header.height > 0 && b.coinbase_payouts.len() <= 1 {
                *solo_blocks.entry(b.header.miner_address.clone()).or_insert(0) += 1;
            }
        }
    }
    let workers: Vec<serde_json::Value> = st
        .pool
        .read()
        .await
        .workers
        .values()
        .map(|w| {
            let mut v = serde_json::to_value(w).unwrap_or_default();
            if let Some(obj) = v.as_object_mut() {
                let sb = *solo_blocks.get(&w.address).unwrap_or(&0);
                obj.insert("solo_blocks".to_string(), serde_json::json!(sb));
            }
            v
        })
        .collect();
    Json(serde_json::json!({ "workers": workers }))
}

async fn api_pool_miner(
    State(st): State<Arc<AppState>>,
    AxumPath(address): AxumPath<String>,
) -> impl IntoResponse {
    let bal = st.chain.read().await.state.balance_of(&address);
    let workers: Vec<_> = st
        .pool
        .read()
        .await
        .workers
        .values()
        .filter(|w| w.address == address)
        .cloned()
        .collect();
    Json(serde_json::json!({
        "address": address,
        "confirmed_balance_mol": bal,
        "confirmed_balance": format_cura(bal),
        "workers": workers,
    }))
}

static UNIQUE_VISITORS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();

fn hash_visitor_ip(ip: &str) -> String {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4;
    for &b in b"curahash-ip-v1:".iter().chain(ip.as_bytes().iter()) {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 ^= (b as u64).wrapping_add(0x9e);
        h2 = h2.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}{:016x}", h1, h2)
}

fn extract_client_ip(headers: &axum::http::HeaderMap) -> String {
    for key in ["cf-connecting-ip", "x-real-ip", "x-forwarded-for"] {
        if let Some(val) = headers.get(key).and_then(|v| v.to_str().ok()) {
            if let Some(first) = val.split(',').next() {
                let ip = first.trim();
                if !ip.is_empty() {
                    return ip.to_lowercase();
                }
            }
        }
    }
    "direct".to_string()
}

async fn api_visits(headers: axum::http::HeaderMap) -> impl IntoResponse {
    const VISITORS_PATH: &str = "/var/lib/curahash/unique_visitors.txt";
    let set_lock = UNIQUE_VISITORS.get_or_init(|| {
        let mut set = std::collections::HashSet::new();
        if let Ok(txt) = std::fs::read_to_string(VISITORS_PATH) {
            for line in txt.lines() {
                let l = line.trim();
                if !l.is_empty() {
                    set.insert(l.to_string());
                }
            }
        }
        std::sync::Mutex::new(set)
    });
    let ip = extract_client_ip(&headers);
    let ip_hash = hash_visitor_ip(&ip);
    let count = {
        let mut guard = set_lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.insert(ip_hash.clone()) {
            let _ = std::fs::create_dir_all("/var/lib/curahash");
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(VISITORS_PATH) {
                use std::io::Write;
                let _ = writeln!(f, "{}", ip_hash);
            }
        }
        guard.len()
    };
    Json(serde_json::json!({ "unique_visitors": count }))
}

const VISITOR_WIDGET_SNIPPET: &str = r#"<div id="ch-visits" style="position:fixed;right:14px;bottom:12px;z-index:900;display:none;align-items:center;gap:6px;padding:4px 10px;border-radius:999px;background:rgba(8,14,26,0.88);border:1px solid rgba(53,217,232,0.28);color:#94a3b8;font:500 11px/1.2 ui-monospace,SFMono-Regular,Menlo,monospace;backdrop-filter:blur(6px);box-shadow:0 4px 14px rgba(0,0,0,0.35);pointer-events:none"><span style="width:6px;height:6px;border-radius:50%;background:#35d9e8;display:inline-block"></span><span id="ch-visits-n">-</span><span>visiteurs</span></div><script>(function(){fetch("/api/visits").then(function(r){return r.json()}).then(function(d){if(d&&typeof d.unique_visitors==="number"){var b=document.getElementById("ch-visits"),n=document.getElementById("ch-visits-n");if(b&&n){n.textContent=d.unique_visitors.toLocaleString("fr-FR");b.style.display="inline-flex"}}}).catch(function(){})})()</script></body>"#;

fn html_with_csp(body: &'static str) -> impl IntoResponse {
    let html = if !body.contains("noindex") && body.contains("</body>") {
        body.replacen("</body>", VISITOR_WIDGET_SNIPPET, 1)
    } else {
        body.to_string()
    };
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'self'; object-src 'none'; base-uri 'self'"),
        ],
        html,
    )
}


const TESTNET_REWARD_POOL_CURA: f64 = 210_000.0; // 1% of 21M halving supply, capped
const TESTNET_REWARD_MAX_SHARE: f64 = 1.00;      // Uncapped pure pro-rata (no per-address cap)

fn compute_testnet_rewards(chain: &crate::chain::Chain) -> Vec<(String, u64, f64, f64)> {
    let mut rows: Vec<(String, u64)> = chain
        .state
        .accounts
        .iter()
        .filter(|(_, a)| a.balance_mol > 0)
        .map(|(addr, a)| (addr.clone(), a.balance_mol))
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    let total_mol: u128 = rows.iter().map(|(_, m)| *m as u128).sum();
    if total_mol == 0 {
        return vec![];
    }
    rows.into_iter()
        .map(|(addr, bal)| {
            let pct = (bal as f64) / (total_mol as f64);
            let capped_pct = pct.min(TESTNET_REWARD_MAX_SHARE);
            let est_mainnet = capped_pct * TESTNET_REWARD_POOL_CURA;
            (addr, bal, pct * 100.0, est_mainnet)
        })
        .collect()
}

async fn api_account(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(address): axum::extract::Path<String>,
) -> Json<serde_json::Value> {
    let c = state.chain.read().await;
    let acct = c.state.accounts.get(&address).cloned().unwrap_or_default();
    let rewards = compute_testnet_rewards(&c);
    let (share_pct, est_mainnet) = rewards
        .iter()
        .find(|(a, _, _, _)| a == &address)
        .map(|(_, _, p, e)| (*p, *e))
        .unwrap_or((0.0, 0.0));
    Json(serde_json::json!({
        "address": address,
        "balance_mol": acct.balance_mol,
        "balance_cura": (acct.balance_mol as f64) / (MOL_PER_CURA as f64),
        "nonce": acct.nonce,
        "chain_id": c.state.chain_id,
        "testnet": c.testnet,
        "testnet_share_pct": share_pct,
        "est_mainnet_reward_cura": est_mainnet,
    }))
}

async fn api_testnet_rewards(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let c = state.chain.read().await;
    let rows = compute_testnet_rewards(&c);
    let items: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(addr, bal, pct, est)| {
            serde_json::json!({
                "address": addr,
                "testnet_balance_cura": (bal as f64) / (MOL_PER_CURA as f64),
                "share_pct": pct,
                "est_mainnet_cura": est,
            })
        })
        .collect();
    Json(serde_json::json!({
        "program": "CuraHash Testnet -> Mainnet Genesis Rewards (1% Capped)",
        "pool_cap_cura": TESTNET_REWARD_POOL_CURA,
        "per_address_cap_pct": TESTNET_REWARD_MAX_SHARE * 100.0,
        "per_address_cap_cura": TESTNET_REWARD_POOL_CURA * TESTNET_REWARD_MAX_SHARE,
        "fair_launch_mined_pct": 99.0,
        "snapshot_height": c.height(),
        "participants": items,
    }))
}

async fn api_testnet_rewards_csv(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let c = state.chain.read().await;
    let rows = compute_testnet_rewards(&c);
    let mut csv = String::from("address,testnet_balance_cura,share_pct,est_mainnet_genesis_cura\n");
    for (addr, bal, pct, est) in rows {
        csv.push_str(&format!(
            "{},{:.8},{:.4},{:.4}\n",
            addr,
            (bal as f64) / (MOL_PER_CURA as f64),
            pct,
            est
        ));
    }
    (
        [
            (axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                axum::http::header::CONTENT_DISPOSITION,
                "attachment; filename=\"curahash_testnet_rewards_snapshot.csv\"",
            ),
        ],
        csv,
    )
}




const CERTIFIED_DIR: &str = "/var/lib/curahash/certified";

async fn api_certified() -> Json<serde_json::Value> {
    let path = format!("{CERTIFIED_DIR}/index.json");
    match std::fs::read_to_string(&path) {
        Ok(txt) => match serde_json::from_str::<serde_json::Value>(&txt) {
            Ok(v) => Json(v),
            Err(_) => Json(serde_json::json!({ "count": 0, "molecules": [] })),
        },
        Err(_) => Json(serde_json::json!({ "count": 0, "molecules": [] })),
    }
}

async fn api_certified_multi_sdf() -> impl IntoResponse {
    let mut combined = String::new();
    if let Ok(entries) = std::fs::read_dir(CERTIFIED_DIR) {
        let mut files: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|f| f.ends_with(".sdf") && f.len() == 68 && f[..64].bytes().all(|b| b.is_ascii_hexdigit()))
            .collect();
        files.sort();
        for f in files {
            if let Ok(txt) = std::fs::read_to_string(format!("{CERTIFIED_DIR}/{f}")) {
                combined.push_str(&txt);
                if !combined.ends_with('\n') {
                    combined.push('\n');
                }
            }
        }
    }
    (
        axum::http::StatusCode::OK,
        [
            (axum::http::header::CONTENT_TYPE, "chemical/x-mdl-sdfile; charset=utf-8"),
            (axum::http::header::CONTENT_DISPOSITION, "attachment; filename=\"curahash_certified_3d.sdf\""),
        ],
        combined,
    )
}

async fn api_certified_fair_bundle() -> Json<serde_json::Value> {
    let certified: serde_json::Value = std::fs::read_to_string(format!("{CERTIFIED_DIR}/index.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({ "count": 0, "molecules": [] }));
    let manifest: serde_json::Value = std::fs::read_to_string("/home/aque/curahash/data_pdb/MANIFEST.json")
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({ "datasets": [] }));
    let chembl_bench: serde_json::Value = std::fs::read_to_string("/home/aque/curahash/data_pdb/chembl_auc_summary.json")
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    Json(serde_json::json!({
        "schema": "curahash-fair-bundle-v1",
        "license": "CC0-1.0 / MIT (Open Science)",
        "fair_principles": ["Findable (InChIKey + PDB SHA256)", "Accessible (HTTP JSON/SDF, zero login)", "Interoperable (MDL SDF v2000 + SMILES + PDB)", "Reusable (Pinned RDKit + AutoDock Vina 1.2.7 + Nonce)"],
        "multi_sdf_url": "/api/certified.sdf",
        "citation_bibtex": "@software{curahash_2026,\n  author = {{CuraHash Project}},\n  title = {CuraHash: Deterministic Proof-of-Useful-Work Molecular Screening},\n  year = {2026},\n  license = {MIT}\n}",
        "pdb_manifest": manifest,
        "chembl_roc_auc_benchmark": chembl_bench,
        "certified_discoveries": certified
    }))
}

async fn api_certified_sdf(
    axum::extract::Path(file): axum::extract::Path<String>,
) -> impl IntoResponse {
    // Strict allowlist: 64-char lowercase hex + ".sdf" (zero path traversal)
    let valid = file.ends_with(".sdf")
        && file.len() == 68
        && file[..64].bytes().all(|b| b.is_ascii_hexdigit());
    if !valid {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "invalid sdf filename".to_string(),
        );
    }
    let path = format!("{CERTIFIED_DIR}/{file}");
    match std::fs::read_to_string(&path) {
        Ok(body) => (
            axum::http::StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "chemical/x-mdl-sdfile; charset=utf-8")],
            body,
        ),
        Err(_) => (
            axum::http::StatusCode::NOT_FOUND,
            [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "sdf not found".to_string(),
        ),
    }
}
async fn api_validation_file(
    axum::extract::Path(file): axum::extract::Path<String>,
) -> impl IntoResponse {
    let (valid, ctype) = if file.ends_with(".json") && file.len() == 69 && file[..64].bytes().all(|b| b.is_ascii_hexdigit()) {
        (true, "application/json; charset=utf-8")
    } else if file.ends_with(".pdf") && file.len() == 68 && file[..64].bytes().all(|b| b.is_ascii_hexdigit()) {
        (true, "application/pdf")
    } else {
        (false, "text/plain; charset=utf-8")
    };
    if !valid {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            b"invalid validation filename".to_vec(),
        );
    }
    let path = format!("/var/lib/curahash/validations/{file}");
    match std::fs::read(&path) {
        Ok(bytes) => (
            axum::http::StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, ctype)],
            bytes,
        ),
        Err(_) => (
            axum::http::StatusCode::NOT_FOUND,
            [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            b"validation report not found".to_vec(),
        ),
    }
}


async fn index_html() -> impl IntoResponse {
    html_with_csp(SITE_HTML)
}

async fn theme_css() -> impl IntoResponse {
    ([(axum::http::header::CONTENT_TYPE, "text/css; charset=utf-8")], THEME_CSS)
}

async fn i18n_js() -> impl IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        I18N_JS,
    )
}

async fn blocks_page() -> impl IntoResponse { axum::response::Html(BLOCKS_HTML) }
async fn miner_page() -> impl IntoResponse {
    axum::response::Html(MINER_HTML)
}

const MINER_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Dashboard Mineur Personnel — CuraHash</title>
<link rel="stylesheet" href="/theme.css">
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-brand-tag">Testnet</span>
    </a>
    <div class="ch-links" id="chNavLinks"><a href="/" class="">Accueil</a><a href="/pool" class="active">Minage</a><a href="/blocks" class="">Blocs</a><a href="/explorer" class="">Explorateur</a><a href="/science" class="">Science</a><a href="/research-observatory" class="">Observatory</a><a href="/wallet" class="">Wallet</a><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Docs</a><a href="#contact" onclick="openChContact(event)">Contact</a></div>
    <div class="ch-nav-right">
      <div class="ch-net-pill" id="chNetPill"><span class="ch-dot"></span><span class="mono" id="chNavHeight">Testnet Live</span></div>
      <div class="ch-lang">
        <button class="ch-lang-btn active" data-lang="fr" onclick="window.__chSetLang&&window.__chSetLang('fr')">FR</button>
        <button class="ch-lang-btn" data-lang="en" onclick="window.__chSetLang&&window.__chSetLang('en')">EN</button>
      </div>
      <a class="ch-btn ch-btn-primary ch-nav-cta" href="/pool">Start Mining</a>
      <button class="ch-nav-burger" aria-label="Menu" onclick="document.getElementById('chNavLinks').classList.toggle('open')">&#9776;</button>
    </div>
  </nav>
</header>
<div id="ch-node-update-banner" style="background:linear-gradient(90deg,rgba(245,158,11,.18),rgba(239,68,68,.16),rgba(245,158,11,.18));border-bottom:1px solid rgba(245,158,11,.45);color:#fef3c7;padding:10px 16px;font-size:13px;line-height:1.45;text-align:center;">
  <div style="max-width:1200px;margin:0 auto;display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:8px 14px;">
    <span style="background:#f59e0b;color:#0b1120;font-weight:800;padding:2px 8px;border-radius:999px;font-size:11px;letter-spacing:.04em;">NODE OPERATORS / OPÉRATEURS DE NŒUDS</span>
    <span><strong>Rotation des maladies active (#2120+ · Cancer → Alzheimer → Parkinson → AMR) :</strong> mettez à jour votre nœud (<code style="background:rgba(15,23,42,.7);padding:2px 6px;border-radius:4px;color:#fde68a;">git pull &amp;&amp; cargo build --release --bin cura-node</code>) · <em>Node operators: please rebuild cura-node to stay synced.</em> <span style="color:#86efac;font-weight:600;">Miners v1.1.0: NO update needed / Mineurs : aucune MAJ requise.</span></span>
  </div>
</div>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <h1>Statistiques Mineur</h1>
      <p class="mono small" id="mAddrDisplay">Saisis ton adresse cura1… ci-dessous</p>
    </div>
    <div class="ch-search-row" style="min-width:320px;max-width:460px;width:100%">
      <input class="ch-input mono" id="mAddrIn" placeholder="cura1…" onkeydown="if(event.key==='Enter')goAddr()">
      <button class="ch-btn ch-btn-primary" onclick="goAddr()">Afficher</button>
    </div>
  </div>

  <div id="mUpdBanner" style="display:none;margin-bottom:16px;border-color:rgba(239,68,68,.45);background:rgba(239,68,68,.08)" class="ch-card">
    <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap">
      <div>
        <span class="ch-badge ch-badge-red" style="margin-right:8px">⚠ Mise à jour du mineur recommandée</span>
        <span class="small">Un de vos workers a un taux de shares rejetés élevé (ancienne version de <span class="mono">cura-miner</span>). Téléchargez la dernière archive (<span class="mono">v1.1.0</span>) pour passer à <strong>0 % de rejet</strong> :</span>
      </div>
      <a class="ch-btn ch-btn-primary ch-btn-sm" href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger la MAJ (.tar.gz)</a>
    </div>
    <div class="ch-code-box" style="margin-top:10px">curl -fsSL https://curahash.be/downloads/curahash-linux-x86_64.tar.gz | tar -xz<button class="ch-btn ch-btn-sm ch-copy-btn" onclick="chCopy(this.parentNode.childNodes[0].textContent,this)">Copier</button></div>
  </div>

  <div class="ch-kpi-grid">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Solde Confirmé</div><div class="ch-kpi-val c-green" id="mBal">—</div><div class="ch-kpi-sub" id="mTnShare">Part Testnet —</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hashrate Personnel</div><div class="ch-kpi-val c-cyan" id="mHash">—</div><div class="ch-kpi-sub" id="mWCount">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Part PPLNS (500)</div><div class="ch-kpi-val c-blue" id="mPplns">—</div><div class="ch-kpi-sub" id="mEstBlk">Est. / bloc PPLNS</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Shares Acceptés</div><div class="ch-kpi-val" id="mShares">—</div><div class="ch-kpi-sub" id="mRej">Rejets : 0</div></div>
  </div>

  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head">
      <h2 class="ch-card-title">Mes Workers</h2>
      <a class="small" href="/pool">← Retour à la Pool</a>
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead><tr><th>Worker</th><th>Mode</th><th>Hashrate</th><th>Diff Share</th><th>Shares OK / Rej</th><th>Dernier vu</th></tr></thead>
        <tbody id="mWBody"><tr><td colspan="6" class="muted">En attente d'une adresse…</td></tr></tbody>
      </table>
    </div>
  </section>

  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head">
      <h2 class="ch-card-title">Paiements &amp; Blocs Récents</h2>
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead><tr><th>Bloc</th><th>Type</th><th>Montant</th><th>Date</th></tr></thead>
        <tbody id="mPBody"><tr><td colspan="4" class="muted">—</td></tr></tbody>
      </table>
    </div>
  </section>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <div class="ch-brand" style="margin-bottom:10px"><img src="/logo.svg" alt="CuraHash"><span>CuraHash</span></div>
      <p class="small muted" style="margin:0;max-width:340px">
        CuraHash — Decentralized Computing for Scientific Discovery. Proof-of-Useful-Work blockchain transforming distributed GPU power into deterministic, verifiable molecular docking research.
      </p>
    </div>
    <div>
      <h4>Infrastructure</h4>
      <ul>
        <li><a href="/pool">Mining Pool (PPLNS &amp; SOLO)</a></li>
        <li><a href="/blocks">Blocs Minés</a></li>
        <li><a href="/explorer">Explorateur Blockchain</a></li>
        <li><a href="/wallet">Web Wallet Non-Custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Scientific Research Explorer</a></li>
        <li><a href="/api/certified.sdf">Export Multi-SDF 3D</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR JSON</a></li>
        <li><a href="/api/info">API Publique (/api/info)</a></li>
      </ul>
    </div>
    <div>
      <h4>Communauté &amp; Contact</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub &amp; Documentation</a></li>
        <li><a href="https://github.com/Curahash/curahash/releases" target="_blank" rel="noopener">Téléchargements Binaires</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord Officiel</a></li>
        <li><a href="#contact" onclick="openChContact(event)">Contact &amp; Support</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Open-Source Protocol · MolHash-V3 + AutoDock Vina 1.2.7 + RDKit</span>
    <span class="mono">In-silico computational research · Not clinically validated medicines</span>
  </div>
</footer>
<div id="chContactModal" style="display:none;position:fixed;inset:0;z-index:9999;background:rgba(2,6,23,.78);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;" onclick="if(event.target===this)closeChContact()">
  <div style="background:#0f172a;border:1px solid rgba(56,189,248,.35);border-radius:16px;max-width:480px;width:100%;padding:24px;color:#e2e8f0;box-shadow:0 24px 60px rgba(0,0,0,.6);">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:19px;color:#f8fafc;">Contact CuraHash</h3>
      <button type="button" onclick="closeChContact()" style="background:none;border:none;color:#94a3b8;font-size:22px;cursor:pointer;line-height:1;">&times;</button>
    </div>
    <p style="margin:0 0 14px;font-size:13px;color:#94a3b8;">Laboratoire, chercheur, mineur, opérateur de nœud ou partenaire ? Votre message arrive directement dans notre boîte privée CuraHash.</p>
    <form id="chContactForm" onsubmit="submitChContact(event)" style="display:flex;flex-direction:column;gap:10px;">
      <input type="text" id="chCName" required maxlength="100" placeholder="Votre nom / Name" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="email" id="chCEmail" required maxlength="150" placeholder="Votre email / Your email" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="text" id="chCOrg" maxlength="120" placeholder="Laboratoire / Organisation (optionnel)" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <select id="chCSubject" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
        <option value="Lab / Academic Collaboration">Laboratoire / Recherche scientifique</option>
        <option value="Mining / Node Support">Minage / Opérateur de nœud</option>
        <option value="Exchange / Partnership">Exchange / Partenariat</option>
        <option value="Bug / Security">Bug / Sécurité</option>
        <option value="Other">Autre / Other</option>
      </select>
      <input type="text" id="chCHp" autocomplete="off" tabindex="-1" style="display:none;" aria-hidden="true">
      <textarea id="chCMsg" required rows="4" maxlength="3000" placeholder="Votre message..." style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;resize:vertical;"></textarea>
      <div id="chCStatus" style="font-size:13px;min-height:18px;"></div>
      <button type="submit" id="chCBtn" style="background:linear-gradient(90deg,#06b6d4,#10b981);color:#04111d;font-weight:700;border:none;border-radius:10px;padding:11px 16px;font-size:14px;cursor:pointer;">Envoyer / Send Message</button>
    </form>
  </div>
</div>
<script>
function openChContact(e){if(e)e.preventDefault();var m=document.getElementById('chContactModal');if(m)m.style.display='flex';}
function closeChContact(){var m=document.getElementById('chContactModal');if(m)m.style.display='none';}
async function submitChContact(e){
  e.preventDefault();
  var btn=document.getElementById('chCBtn'), st=document.getElementById('chCStatus');
  btn.disabled=true; st.style.color='#38bdf8'; st.textContent='Envoi en cours...';
  try{
    var r=await fetch('/api/contact',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({
      name:document.getElementById('chCName').value.trim(),
      email:document.getElementById('chCEmail').value.trim(),
      organization:(document.getElementById('chCOrg')?document.getElementById('chCOrg').value.trim():''),
      subject:document.getElementById('chCSubject').value,
      message:document.getElementById('chCMsg').value.trim(),
      website:document.getElementById('chCHp').value
    })});
    var d=await r.json();
    if(r.ok && d.ok){
      st.style.color='#34d399'; st.textContent='Message envoyé avec succès ! Nous vous répondrons rapidement.';
      document.getElementById('chContactForm').reset();
      setTimeout(closeChContact, 1800);
    }else{
      st.style.color='#f87171'; st.textContent=d.error||'Erreur lors de l envoi.';
    }
  }catch(_){st.style.color='#f87171'; st.textContent='Erreur réseau, réessayez.';}
  btn.disabled=false;
}
</script>
<script src="/i18n.js"></script>
<script>
(function(){
  window.chFmtHash = function(h){
    h = Number(h||0);
    if(!isFinite(h) || h<=0) return '0 mol/s';
    if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
    if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
    if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
    return Math.round(h)+' mol/s';
  };
  window.chShort = function(s, a, b){
    if(!s) return '—'; s = String(s);
    a = a||10; b = b||6;
    return s.length <= a+b+3 ? s : s.slice(0,a)+'…'+s.slice(-b);
  };
  window.chAgo = function(ts){
    if(!ts) return '—';
    const d = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
    if(d < 60) return d+'s';
    if(d < 3600) return Math.floor(d/60)+'m '+ (d%60)+'s';
    if(d < 86400) return Math.floor(d/3600)+'h';
    return Math.floor(d/86400)+'j';
  };
  window.chCopy = function(txt, btn){
    navigator.clipboard.writeText(txt).then(function(){
      if(!btn) return;
      const old = btn.textContent; btn.textContent = 'Copié ✓';
      setTimeout(function(){ btn.textContent = old; }, 1400);
    });
  };
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el = document.getElementById('chNavHeight');
    if(el && d && d.height != null) el.textContent = 'Testnet #' + Number(d.height).toLocaleString();
  }).catch(()=>{});

  // 100% Complete Bidirectional FR <-> EN Switcher (instant, zero-freeze, covers static + dynamic + placeholders)
  const CH_FR_TO_EN = {
    // Nav & Footer
    "Accueil":"Home","Minage":"Mining","Blocs":"Blocks","Explorateur":"Explorer","Science":"Science","Wallet":"Wallet",
    "Commencer à miner":"Start Mining","Explorer les Résultats Scientifiques":"Explore Scientific Results",
    "Blocs Minés":"Mined Blocks","Explorateur Blockchain":"Blockchain Explorer","Web Wallet Non-Custodial":"Non-Custodial Web Wallet",
    "Science & Données":"Science & Data","Export Multi-SDF 3D":"Multi-SDF 3D Export","Bundle FAIR JSON":"FAIR JSON Bundle",
    "API Publique (/api/info)":"Public API (/api/info)","Communauté & Contact":"Community & Contact",
    "Discord Officiel":"Official Discord","GitHub & Documentation":"GitHub & Documentation",
    "Téléchargements Binaires":"Binary Downloads","Contact & Support":"Contact & Support",
    // Home (/)
    "Comment fonctionne le Proof-of-Useful-Work CuraHash":"How CuraHash Proof-of-Useful-Work Works",
    "Puissance de calcul distribuée":"Distributed Computing Power",
    "Les mineurs GPU et CPU rejoignent le réseau en mode SOLO ou PPLNS directement sur n'importe quel nœud complet, sans infrastructure centralisée.":"GPU and CPU miners join the network in SOLO or PPLNS mode directly on any full node, without centralized pool infrastructure.",
    "Docking moléculaire déterministe":"Deterministic Molecular Docking",
    "Chaque hash évalue des ligands contre 10 cibles biologiques PDB réelles (MolHash-V3), puis les meilleurs candidats sont recertifiés en 3D par AutoDock Vina 1.2.7 et RDKit.":"Every hash evaluates ligands against 10 real RCSB PDB biological targets (MolHash-V3), then top candidates are independently recertified in 3D by AutoDock Vina 1.2.7 and RDKit.",
    "Résultats ouverts et vérifiables":"Open & Verifiable Results",
    "Les molécules candidates, scores d'affinité, filtres médicinaux (PAINS, Brenk, Lipinski) et structures 3D (.SDF / FAIR JSON) sont publiés librement pour la recherche.":"Candidate molecules, binding affinity scores, medicinal chemistry filters (PAINS, Brenk, Lipinski) and 3D structures (.SDF / FAIR JSON) are openly published for research.",
    "Derniers Blocs Validés":"Latest Validated Blocks","Tous les blocs →":"All blocks →",
    "Candidats Moléculaires 3D (Vina 1.2.7)":"3D Molecular Candidates (Vina 1.2.7)","Ouvrir en 3D →":"Open in 3D →",
    "Explorateur 3D →":"3D Explorer →","10 CURA / bloc":"10 CURA / block","Rigs GPU / CPU":"GPU / CPU Rigs",
    "Chargement de la structure 3D certifiée…":"Loading certified 3D structure…",
    "Mineur / Pool":"Miner / Pool","Cible":"Target","Affinité":"Affinity","Âge":"Age","Cible PDB":"PDB Target",
    "Famille":"Family","Score Vina":"Vina Score","Statut":"Status","Certifiée":"Certified","Analysée":"Analyzed",
    // Pool (/pool)
    "Nœud complet & pool intégrée · PPLNS (frais 2 % Pot de Listing) & SOLO simultané · Sans serveur central":"Full node & built-in pool · Simultaneous PPLNS (2% Listing Treasury fee) & SOLO · Zero central server",
    "Mes Stats":"My Stats","Hashrate Réseau":"Network Hashrate","Hashrate Pool":"Pool Hashrate",
    "Mineurs / Workers":"Miners / Workers","Connectés en direct":"Connected live","Difficulté Réseau":"Network Difficulty",
    "Blocs PPLNS":"PPLNS Blocks","Blocs SOLO":"SOLO Blocks","Récompense / Temps":"Reward / Block Time",
    "Cible ~60 s":"Target ~60 s","Pot de Listing (2 %)":"Listing Treasury (2%)",
    "Fin du Testnet & Mainnet :":"Testnet End & Mainnet:",
    "20 000 blocs ou 27 janvier 2027 · 1 % Mainnet (210 000 CURA) distribués au prorata · Snapshot annoncé 72 h avant":"20,000 blocks or January 27, 2027 · 1% Mainnet (210,000 CURA) distributed pro-rata · Snapshot announced 72h in advance",
    "Évolution du Hashrate":"Hashrate Evolution","Données réelles":"Real live data","Difficulté":"Difficulty","7J":"7D",
    "Production de Blocs (PPLNS vs SOLO)":"Block Production (PPLNS vs SOLO)","25 derniers blocs · Intervalles & mode":"Last 25 blocks · Intervals & mode",
    "Minage PPLNS (Recommandé)":"PPLNS Mining (Recommended)","Fenêtre 500 shares · Frais 2 %":"500-share window · 2% fee",
    "Paiements proportionnels directs dans la coinbase de chaque bloc PPLNS trouvé.":"Direct proportional payouts in the coinbase of every PPLNS block found.",
    "Minage SOLO Direct":"Direct SOLO Mining","100 % du bloc · 0 % frais":"100% of block · 0% fee",
    "Info Réseau :":"Network Notice:",
    "le minage":"SOLO mining","va prochainement passer":"will soon transition to","en local sur votre propre PC":"local mode on your own PC",
    "(via votre propre":"(via your own","connecté en P2P) afin de renforcer et décentraliser le réseau CuraHash.":"connected over P2P) to strengthen and decentralize the CuraHash network.",
    "Minez en SOLO directement sur votre nœud local (":"Mine SOLO directly on your local node (",
    "Binaires officiels (Linux x86_64 CUDA/OpenCL/CPU) :":"Official binaries (Linux x86_64 CUDA/OpenCL/CPU):",
    "· Port P2P":"· P2P Port","Télécharger cura-miner (.tar.gz)":"Download cura-miner (.tar.gz)","Télécharger cura-node (GitHub) ↗":"Download cura-node (GitHub) ↗",
    "Workers Connectés":"Connected Workers","Worker ↕":"Worker ↕","Adresse ↕":"Address ↕","Mode":"Mode",
    "Hashrate ↕":"Hashrate ↕","Diff Share":"Share Diff","Shares OK / Rej ↕":"Shares OK / Rej ↕","Dernière activité":"Last seen",
    "Réseau (SOLO)":"Network (SOLO)","À jour":"Up to date","⚠ MAJ requise":"⚠ Update needed",
    "Historique des Blocs & Récompenses":"Block & Reward History","Bloc":"Block","Mineur":"Miner","Récompense":"Reward",
    "Copier":"Copy","Aucun worker actif.":"No active workers.","Collecte des mesures réelles en cours…":"Collecting live measurements…",
    "Collecte de la difficulté…":"Collecting difficulty data…",
    // Miner (/miner)
    "Statistiques Mineur":"Miner Statistics","Saisis ton adresse cura1… ci-dessous":"Enter your cura1… address below",
    "Afficher":"Show","⚠ Mise à jour du mineur recommandée":"⚠ Miner update recommended",
    "Un de vos workers a un taux de shares rejetés élevé (ancienne version de":"One of your workers has a high rejected share rate (outdated version of",
    "). Téléchargez la dernière archive (":"). Download the latest archive (",
    ") pour passer à":") to reach","0 % de rejet":"0% rejects","Télécharger la MAJ (.tar.gz)":"Download Update (.tar.gz)",
    "Solde Confirmé":"Confirmed Balance","Part Testnet —":"Testnet Share —","Hashrate Personnel":"Personal Hashrate",
    "Part PPLNS (500)":"PPLNS Share (500)","Est. / bloc PPLNS":"Est. / PPLNS block","Shares Acceptés":"Accepted Shares",
    "Mes Workers":"My Workers","← Retour à la Pool":"← Back to Pool","Shares OK / Rej":"Shares OK / Rej","Dernier vu":"Last seen",
    "En ligne":"Online","Hors ligne":"Offline","Paiements & Blocs Récents":"Recent Payouts & Blocks",
    "Type":"Type","Montant":"Amount","Date":"Date","En attente d'une adresse…":"Waiting for an address…",
    "Aucun worker enregistré pour cette adresse.":"No workers recorded for this address.",
    "Aucun paiement récent enregistré.":"No recent payouts recorded.",
    // Blocks & Explorer
    "Historique des blocs validés avec méthode (PPLNS / SOLO) et preuve scientifique associée":"History of validated blocks with method (PPLNS / SOLO) and associated scientific proof",
    "Rechercher":"Search","Total Blocs":"Total Blocks","Depuis #1":"Since #1","Récompense Bloc":"Block Reward",
    "Tous":"All","Clique sur un bloc pour voir sa fiche complète & sa Preuve Scientifique":"Click any block to inspect its full record & Scientific Proof",
    "Hauteur":"Height","Hash":"Hash","Méthode":"Method","← Précédent":"← Prev","Suivant →":"Next →","Précédent":"Prev",
    "Fermer ✕":"Close ✕","Exporter CSV":"Export CSV","Hash complet":"Full Hash","Bloc précédent":"Previous Block",
    "Transactions":"Transactions","Formule / Ligand":"Formula / Ligand","Score d'affinité":"Affinity Score",
    "Algorithme":"Algorithm","MolHash-V3 (68.7B) · déterministe bit-à-bit":"MolHash-V3 (68.7B) · bit-exact deterministic",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer",
    "Recherche instantanée par adresse (":"Instant lookup by address (",
    "), hash de transaction, hash de bloc ou hauteur":"), transaction hash, block hash, or height",
    "Hauteur de Chaîne":"Chain Height","Blocs confirmés":"Confirmed blocks","En attente":"Pending",
    "Derniers Blocs":"Latest Blocks","Vue complète →":"Full view →","Activité & Transactions Récentes":"Recent Activity & Transactions",
    "Adresse":"Address","Ouvrir":"Open","Aucune transaction.":"No transactions.","Fiche Adresse":"Address Record",
    "Stats Mineur →":"Miner Stats →","Fiche Transaction":"Transaction Record","Expéditeur":"Sender","Destinataire":"Recipient",
    "Frais":"Fee","Statut / Bloc":"Status / Block","Bloc introuvable.":"Block not found.","Transaction introuvable.":"Transaction not found.",
    // Science (/science)
    "Criblage déterministe MolHash-V3 · Recertification 3D AutoDock Vina 1.2.7 + filtres médicinaux RDKit (PAINS, Brenk, Lipinski, Veber)":"Deterministic MolHash-V3 screening · AutoDock Vina 1.2.7 3D recertification + RDKit medicinal filters (PAINS, Brenk, Lipinski, Veber)",
    "Export CSV":"Export CSV","Cadre Méthodologique & Transparence":"Methodological Framework & Transparency",
    "Les scores AutoDock Vina 1.2.7 et les métriques de criblage sont des":"AutoDock Vina 1.2.7 scores and screening metrics are",
    "prédictions informatiques":"computational predictions",
    "de priorisation de candidats ; ils ne prouvent pas une efficacité clinique et nécessitent des validations expérimentales en laboratoire (":"for candidate prioritization; they do not prove clinical efficacy and require experimental laboratory validation (",
    "Cibles PDB":"PDB Targets","Certifiées Vina":"Vina Certified","Analysées 3D":"3D Analyzed",
    "Blocs Scientifiques":"Scientific Blocks","Candidats on-chain":"On-chain candidates","Meilleur Score Vina":"Best Vina Score",
    "Plus négatif = plus fort":"More negative = stronger",
    "Sélectionne une molécule dans le catalogue ci-dessous pour inspecter sa structure 3D (.SDF)":"Select any molecule in the catalog below to inspect its 3D structure (.SDF)",
    "Visualiseur 3D WebGL (3Dmol.js · Protéine PDB + Ligand)":"WebGL 3D Viewer (3Dmol.js · PDB Protein + Ligand)",
    "Protéine PDB: OFF":"PDB Protein: OFF","Protéine PDB: ON":"PDB Protein: ON","Rotation":"Spin",
    "Détails & Contexte de Docking":"Docking Details & Context","Clique sur une ligne du catalogue":"Click a row in the catalog",
    "Citation BibTeX :":"BibTeX Citation:","Catalogue Moléculaire (Clique sur une ligne pour la voir en 3D)":"Molecular Catalog (Click any row to inspect in 3D)",
    "Toutes":"All","Certifiées uniquement":"Certified only","Famille & SMILES":"Family & SMILES",
    "Filtres Médicinaux":"Medicinal Filters","Exports":"Exports","Voir 3D":"View 3D",
    "10 Cibles Thérapeutiques PDB":"10 Therapeutic PDB Targets","Rotation déterministe sur chaque bloc CuraHash":"Deterministic rotation on every CuraHash block",
    "Scientific Evidence — Méthodologie, Cibles PDB & Reproductibilité":"Scientific Evidence — Methodology, PDB Targets & Reproducibility",
    "PROTOCOLE & LOGICIELS":"PROTOCOL & SOFTWARE","Pipeline déterministe vérifiable":"Verifiable Deterministic Pipeline",
    "1. Criblage déterministe":"1. Deterministic screening","MolHash-V3 (68,7 Md combinaisons)":"MolHash-V3 (68.7B combinations)",
    "lié au consensus PoUW.":"bound to PoUW consensus.","2. Conformères 3D & filtres médicinaux":"2. 3D conformers & medicinal filters",
    "3. Recertification 3D indépendante par":"3. Independent 3D recertification with",
    "sur les structures cristallographiques RCSB PDB officielles.":"against official RCSB PDB crystal structures.",
    "VALIDATION STATISTIQUE & LIMITES":"STATISTICAL VALIDATION & LIMITS","Contexte ChEMBL & contrôle négatif":"ChEMBL Context & Negative Control",
    "Les benchmarks internes contre des composés actifs ChEMBL et leurres physico-chimiques (":"Internal benchmarks against ChEMBL active compounds and physicochemical decoys (",
    ") servent uniquement à calibrer la fonction de score. Un":") are used solely to calibrate the scoring function. A",
    "ROC-AUC élevé sur un petit échantillon ciblé":"high ROC-AUC on a small targeted calibration set",
    "reflète une séparation sur ce jeu de calibration,":"reflects separation on that calibration set,",
    "pas une généralisation universelle ni une preuve clinique":"not universal generalization or clinical proof",
    ". Toute molécule candidate reste un résultat":". Every candidate molecule remains an",
    "devant être synthétisé et testé en laboratoire (":"requiring chemical synthesis and laboratory testing (",
    "Structure Cristallographique (RCSB PDB)":"Crystal Structure (RCSB PDB)","Fichier 3D Local":"Local 3D File","Source Officielle":"Official Source",
    "Ribosome 50S / cible antibactérienne":"50S Ribosome / antibacterial target",
    "Protéase NS2B-NS3 (Flavivirus / Dengue)":"NS2B-NS3 Protease (Flavivirus / Dengue)",
    "Enzyme cible antimicrobienne (RCSB 3IUT)":"Antimicrobial target enzyme (RCSB 3IUT)",
    "Cible bactérienne à haute priorité (RCSB 3QGT)":"High-priority bacterial target (RCSB 3QGT)",
    "Cible enzymatique pathogène (RCSB 3UE3)":"Pathogen enzymatic target (RCSB 3UE3)",
    "Cible structurale validée (RCSB 3UHM)":"Validated structural target (RCSB 3UHM)",
    "Cible protéique antibactérienne (RCSB 4K4O)":"Antibacterial protein target (RCSB 4K4O)",
    "(Tuberculose)":"(Tuberculosis)",
    "Cible protéique validée (RCSB 5E1L)":"Validated protein target (RCSB 5E1L)",
    "Protéase principale Mpro (SARS-CoV-2)":"Main Protease Mpro (SARS-CoV-2)",
    "Propriétés":"Properties","Filtres RDKit":"RDKit Filters","Logiciels":"Software","Données 3D":"3D Data",".PDB Protéine":".PDB Protein",
    "Meilleure affinité":"Best affinity","Candidats":"Candidates","Score Vina 1.2.7":"Vina 1.2.7 Score"
  };
  const CH_EN_TO_FR = {
    "Turning Computing Power Into Scientific Discovery.":"Transformer la Puissance de Calcul en Découverte Scientifique.",
    "CuraHash is a decentralized scientific computing network transforming distributed GPU power into verifiable molecular research.":"CuraHash est un réseau de calcul scientifique décentralisé qui transforme la puissance GPU distribuée en recherche moléculaire vérifiable.",
    "Start Mining":"Commencer à miner","Explore Scientific Results":"Explorer les Résultats Scientifiques",
    "Network Hashrate":"Hashrate Réseau","Active Miners":"Mineurs Actifs","Active Workers":"Workers Actifs",
    "Blocks Mined":"Blocs Minés","Docking Certified":"Docking Certifié","Total Rewards":"Récompenses Totales",
    "Mining Operations Dashboard":"Tableau de Bord Opérations Minage",
    "Scientific Research Explorer":"Explorateur de Recherche Scientifique",
    "In-silico computational research · Not clinically validated medicines":"Recherche informatique in silico · Ne constitue pas un médicament validé cliniquement",
    "Loading…":"Chargement…","No data":"Aucune donnée"
  };
  const CH_PH_EN = {
    "Filtrer adresse ou worker…":"Filter address or worker…",
    "Suivre mon adresse cura1… (page dédiée)":"Track my cura1… address (dedicated page)",
    "Adresse cura1..., hash TX, hash de bloc ou hauteur (ex: 120)…":"cura1... address, TX hash, block hash, or height (e.g. 120)…",
    "Filtrer PDB, famille ou SMILES…":"Filter PDB, family, or SMILES…",
    "Rechercher par hauteur (#120) ou hash…":"Search by height (#120) or hash…"
  };
  function chTranslateDynamic(txt, lang){
    if(lang === 'en'){
      return txt
        .replace(/Bloc #/g, 'Block #')
        .replace(/Dernier #/g, 'Latest #')
        .replace(/ shares acceptés/g, ' shares accepted')
        .replace(/ nœuds P2P/g, ' P2P nodes')
        .replace(/Moy\. (\d+) s \/ bloc/g, 'Avg. $1 s / block')
        .replace(/il y a (\d+ [smhj])/g, '$1 ago')
        .replace(/Rejets : /g, 'Rejected: ')
        .replace(/ en ligne \/ (\d+) worker\(s\)/g, ' online / $1 worker(s)')
        .replace(/Part Mainnet ≈ /g, 'Mainnet Share ≈ ')
        .replace(/Part Testnet au prorata/g, 'Pro-rata Testnet share')
        .replace(/\/ 20 000 blocs/g, '/ 20,000 blocks')
        .replace(/ points réels · Pic /g, ' real points · Peak ')
        .replace(/Évolution Difficulté LWMA \(/g, 'LWMA Difficulty Evolution (')
        .replace(/ blocs · Pic /g, ' blocks · Peak ')
        .replace(/\/ bloc PPLNS/g, '/ PPLNS block');
    }
    return txt;
  }
  const CH_ORIG = new WeakMap();
  const CH_LAST = new WeakMap();
  const CH_PH_ORIG = new WeakMap();
  function applyChLang(lang){
    document.documentElement.lang = lang;
    localStorage.setItem('cura_lang', lang);
    document.querySelectorAll('.ch-lang-btn').forEach(b=> b.classList.toggle('active', b.getAttribute('data-lang')===lang));
    const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    let n;
    while((n = w.nextNode())){
      if(!n.parentElement || /^(SCRIPT|STYLE|TEXTAREA|INPUT)$/.test(n.parentElement.tagName)) continue;
      const cur = n.nodeValue;
      if(!CH_ORIG.has(n) || (CH_LAST.has(n) && cur !== CH_LAST.get(n))) CH_ORIG.set(n, cur);
      const orig = CH_ORIG.get(n);
      const trimmed = orig.trim();
      let target;
      if(lang === 'fr'){
        const mapped = CH_EN_TO_FR[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : orig;
      } else {
        const mapped = CH_FR_TO_EN[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : chTranslateDynamic(orig, 'en');
      }
      if(n.nodeValue !== target) n.nodeValue = target;
      CH_LAST.set(n, target);
    }
    document.querySelectorAll('input[placeholder]').forEach(inp=>{
      if(!CH_PH_ORIG.has(inp)) CH_PH_ORIG.set(inp, inp.placeholder);
      const orig = CH_PH_ORIG.get(inp);
      inp.placeholder = lang === 'en' ? (CH_PH_EN[orig] || orig) : orig;
    });
  }
  window.__chSetLang = applyChLang;
  const initLang = localStorage.getItem('cura_lang') || 'fr';
  setTimeout(()=>applyChLang(initLang), 100);
  setInterval(()=>{
    const l = localStorage.getItem('cura_lang') || 'fr';
    if(l === 'en') applyChLang('en');
  }, 2500);

  // Zero-dependency, 100% CSP-safe interactive 3D MOL/SDF Molecular Renderer (real 3D X/Y/Z atoms + bonds)
  window.chMol3D = function(container, sdfText, opts){
    opts = opts || {};
    const lines = String(sdfText||'').split(String.fromCharCode(10));
    if(lines.length < 5) return null;
    const counts = lines[3] || '';
    const nAtoms = parseInt(counts.slice(0,3).trim(), 10) || 0;
    const nBonds = parseInt(counts.slice(3,6).trim(), 10) || 0;
    if(!nAtoms) return null;
    const rawAtoms = [], rawBonds = [], countsEl = {};
    for(let i=0;i<nAtoms;i++){
      const L = lines[4+i] || '';
      const x = parseFloat(L.slice(0,10)), y = parseFloat(L.slice(10,20)), z = parseFloat(L.slice(20,30));
      const el = (L.slice(31,34).trim() || 'C').toUpperCase();
      if(!isFinite(x)) continue;
      countsEl[el] = (countsEl[el]||0) + 1;
      rawAtoms.push({x,y,z,el});
    }
    if(!rawAtoms.length) return null;
    for(let i=0;i<nBonds;i++){
      const L = lines[4+nAtoms+i] || '';
      const a = (parseInt(L.slice(0,3).trim(),10)||0)-1;
      const b = (parseInt(L.slice(3,6).trim(),10)||0)-1;
      const ord = parseInt(L.slice(6,9).trim(),10)||1;
      if(a>=0 && b>=0 && a<rawAtoms.length && b<rawAtoms.length) rawBonds.push({a,b,ord});
    }
    // Hide hydrogens by default (standard medicinal chemistry 3D view: PyMOL/ChimeraX) so each scaffold's rings & heteroatoms stand out clearly
    const mapIdx = new Array(rawAtoms.length).fill(-1);
    const atoms = [], bonds = [];
    let cx=0, cy=0, cz=0;
    rawAtoms.forEach((a,idx)=>{
      if(a.el === 'H') return;
      mapIdx[idx] = atoms.length;
      atoms.push({x:a.x, y:a.y, z:a.z, el:a.el});
      cx+=a.x; cy+=a.y; cz+=a.z;
    });
    if(!atoms.length) return null;
    cx/=atoms.length; cy/=atoms.length; cz/=atoms.length;
    let maxR = 1;
    atoms.forEach(a=>{ a.x-=cx; a.y-=cy; a.z-=cz; const r=Math.hypot(a.x,a.y,a.z); if(r>maxR) maxR=r; });
    rawBonds.forEach(b=>{
      const na = mapIdx[b.a], nb = mapIdx[b.b];
      if(na>=0 && nb>=0) bonds.push({a:na, b:nb, ord:b.ord});
    });
    const orderEl = ['C','H','N','O','F','CL','BR','S','P'];
    const formula = orderEl.filter(e=>countsEl[e]).map(e => (e.length>1?e[0]+e.slice(1).toLowerCase():e) + (countsEl[e]>1?countsEl[e]:'')).join('');
    const hudTxt = `${formula} · ${atoms.length} atomes lourds · ${bonds.length} liaisons (H masqués)`;
    const COL = {C:'#35D9E8', N:'#3185FF', O:'#EF4444', S:'#F59E0B', F:'#32D583', CL:'#32D583', BR:'#A78BFA', P:'#F97316', H:'#94A3B8'};
    const RAD = {C:0.42, N:0.40, O:0.39, S:0.48, F:0.36, CL:0.46, H:0.24};
    container.innerHTML = '';
    const cv = document.createElement('canvas');
    cv.style.cssText = 'width:100%;height:100%;display:block;cursor:grab';
    container.appendChild(cv);
    const ctx = cv.getContext('2d');
    let rx = 0.35, ry = 0.4, zoom = 1.0, spin = opts.spin !== false, style = opts.style || 'stick';
    let drag = false, lx = 0, ly = 0, raf = 0;

    cv.onpointerdown = e => { drag = true; lx = e.clientX; ly = e.clientY; cv.style.cursor='grabbing'; cv.setPointerCapture(e.pointerId); };
    cv.onpointerup = () => { drag = false; cv.style.cursor='grab'; };
    cv.onpointermove = e => { if(!drag) return; ry += (e.clientX-lx)*0.01; rx += (e.clientY-ly)*0.01; lx=e.clientX; ly=e.clientY; };
    cv.onwheel = e => { e.preventDefault(); zoom = Math.max(0.55, Math.min(2.2, zoom * (e.deltaY>0 ? 0.92 : 1.08))); };

    function frame(){
      const dpr = window.devicePixelRatio || 1;
      const w = container.clientWidth || 420, h = container.clientHeight || 340;
      if(cv.width !== Math.round(w*dpr) || cv.height !== Math.round(h*dpr)){ cv.width = Math.round(w*dpr); cv.height = Math.round(h*dpr); }
      ctx.setTransform(dpr,0,0,dpr,0,0);
      const bg = ctx.createRadialGradient(w*0.5,h*0.45,10,w*0.5,h*0.5,Math.max(w,h)*0.65);
      bg.addColorStop(0,'#122238'); bg.addColorStop(1,'#080D18');
      ctx.fillStyle = bg; ctx.fillRect(0,0,w,h);

      if(spin && !drag) ry += 0.008;
      const sx = Math.sin(rx), cxr = Math.cos(rx), sy = Math.sin(ry), cyr = Math.cos(ry);
      const scale = (Math.min(w,h) * 0.37 / maxR) * zoom;
      const proj = atoms.map(a=>{
        const x1 = a.x*cyr + a.z*sy, z1 = -a.x*sy + a.z*cyr;
        const y2 = a.y*cxr - z1*sx, z2 = a.y*sx + z1*cxr;
        const p = 1 / (1 - z2/(maxR*4.5));
        return {x: w/2 + x1*scale*p, y: h/2 - y2*scale*p, z: z2, p, el: a.el};
      });

      const items = [];
      bonds.forEach(b=> items.push({t:'b', z:(proj[b.a].z+proj[b.b].z)/2, b}));
      proj.forEach((p,i)=> items.push({t:'a', z:p.z, p, i}));
      items.sort((u,v)=> u.z - v.z);

      items.forEach(it=>{
        if(it.t==='b'){
          const p1 = proj[it.b.a], p2 = proj[it.b.b];
          const dx = p2.x-p1.x, dy = p2.y-p1.y, len = Math.hypot(dx,dy)||1;
          const nx = -dy/len*2.3, ny = dx/len*2.3;
          ctx.strokeStyle = style==='surface' ? 'rgba(139,155,178,0.45)' : 'rgba(148,163,184,0.72)';
          ctx.lineWidth = Math.max(1.5, 2.8 * ((p1.p+p2.p)/2));
          ctx.lineCap = 'round';
          if(it.b.ord === 2){
            ctx.beginPath(); ctx.moveTo(p1.x+nx,p1.y+ny); ctx.lineTo(p2.x+nx,p2.y+ny); ctx.stroke();
            ctx.beginPath(); ctx.moveTo(p1.x-nx,p1.y-ny); ctx.lineTo(p2.x-nx,p2.y-ny); ctx.stroke();
          } else {
            ctx.beginPath(); ctx.moveTo(p1.x,p1.y); ctx.lineTo(p2.x,p2.y); ctx.stroke();
          }
        } else {
          const p = it.p, col = COL[p.el] || '#35D9E8';
          const baseR = (RAD[p.el] || 0.4) * scale * p.p * (style==='surface' ? 1.85 : 0.72);
          if(style==='surface'){
            ctx.fillStyle = col + '26';
            ctx.beginPath(); ctx.arc(p.x, p.y, baseR, 0, Math.PI*2); ctx.fill();
            ctx.strokeStyle = col + '55'; ctx.lineWidth = 1; ctx.stroke();
          } else {
            const g = ctx.createRadialGradient(p.x-baseR*0.32, p.y-baseR*0.32, baseR*0.1, p.x, p.y, baseR);
            g.addColorStop(0, '#FFFFFF'); g.addColorStop(0.28, col); g.addColorStop(1, '#081222');
            ctx.fillStyle = g;
            ctx.beginPath(); ctx.arc(p.x, p.y, Math.max(3, baseR), 0, Math.PI*2); ctx.fill();
            if(p.el !== 'C' && baseR > 5.5){
              ctx.fillStyle = '#FFFFFF';
              ctx.font = '700 ' + Math.round(Math.min(11, baseR*1.1)) + 'px monospace';
              ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
              ctx.fillText(p.el, p.x, p.y + 0.5);
            }
          }
        }
      });
      ctx.fillStyle = 'rgba(139,155,178,0.85)';
      ctx.font = '11px monospace';
      ctx.textAlign = 'left'; ctx.textBaseline = 'top';
      ctx.fillText(hudTxt, 12, 10);
      raf = requestAnimationFrame(frame);
    }
    frame();
    return {
      setStyle: s => { style = s; },
      toggleSpin: () => { spin = !spin; },
      reset: () => { rx = 0.35; ry = 0.4; zoom = 1.0; },
      destroy: () => cancelAnimationFrame(raf)
    };
  };
})();
</script>
<script>
const qp = new URLSearchParams(location.search);
let curAddr = (qp.get('addr') || localStorage.getItem('cura_last_addr') || '').trim();
if(curAddr) document.getElementById('mAddrIn').value = curAddr;

function goAddr(){
  const a = (document.getElementById('mAddrIn').value||'').trim();
  if(!a) return;
  localStorage.setItem('cura_last_addr', a);
  location.href = '/miner?addr=' + encodeURIComponent(a);
}

async function loadMiner(){
  if(!curAddr) return;
  document.getElementById('mAddrDisplay').textContent = curAddr;
  try {
    const [d, tn, txs, pw] = await Promise.all([
      fetch('/api/pool/miner/' + encodeURIComponent(curAddr)).then(r=>r.json()),
      fetch('/api/testnet/rewards').then(r=>r.json()).catch(()=>({participants:[]})),
      fetch('/api/address/' + encodeURIComponent(curAddr) + '/txs').then(r=>r.json()).catch(()=>({transactions:[]})),
      fetch('/api/pool/workers').then(r=>r.json()).catch(()=>({workers:[]})),
    ]);
    const now = Math.floor(Date.now()/1000);
    const ws = (d.workers || []).filter(w => (now - Number(w.last_seen||0)) <= 1800);
    const onlineWs = ws.filter(w => (now - Number(w.last_seen||0)) < 300);
    const hashWs = onlineWs.length ? onlineWs : ws;
    const totalHash = hashWs.reduce((s,w)=> s + Number(w.reported_hashrate_lps || w.est_hashrate_lps || 0), 0);
    const totalAcc = ws.reduce((s,w)=> s + Number(w.shares_accepted||0), 0);
    const totalRej = ws.reduce((s,w)=> s + Number(w.shares_rejected||0), 0);
    const bal = d.confirmed_balance_mol != null ? Number(d.confirmed_balance_mol)/1e8 : Number(txs.balance_cura || 0);

    // Compute live PPLNS share % from active PPLNS workers
    const allPplns = (pw.workers||[]).filter(w => String(w.mode||'').toLowerCase()!=='solo' && (now - Number(w.last_seen||0)) < 300);
    const totPplnsH = allPplns.reduce((s,w)=> s + Number(w.reported_hashrate_lps || w.est_hashrate_lps || 0), 0);
    const myPplnsH = onlineWs.filter(w => String(w.mode||'').toLowerCase()!=='solo').reduce((s,w)=> s + Number(w.reported_hashrate_lps || w.est_hashrate_lps || 0), 0);
    const pct = totPplnsH > 0 ? Math.min(100, (myPplnsH / totPplnsH) * 100) : 0;

    document.getElementById('mBal').textContent = bal.toFixed(4) + ' tCURA';
    const me = (tn.participants||[]).find(p=>p.address===curAddr);
    document.getElementById('mTnShare').textContent = `Mainnet 1:1 = ${bal.toFixed(4)} CURA (plafond 210 000 CURA / 20 000 blocs)`;
    document.getElementById('mHash').textContent = chFmtHash(totalHash);
    document.getElementById('mWCount').textContent = `${onlineWs.length} en ligne / ${ws.length} worker(s)`;
    document.getElementById('mPplns').textContent = pct.toFixed(2) + ' %';
    document.getElementById('mEstBlk').textContent = `≈ ${(pct/100*9.8).toFixed(3)} CURA / bloc PPLNS`;
    document.getElementById('mShares').textContent = totalAcc.toLocaleString();
    document.getElementById('mRej').textContent = 'Rejets : ' + totalRej.toLocaleString();

    let anyNeedsUpd = false;
    document.getElementById('mWBody').innerHTML = ws.map(w=>{
      const isSolo = String(w.mode||'').toLowerCase() === 'solo';
      const online = (now - Number(w.last_seen||0)) < 300;
      const hr = online ? Number(w.reported_hashrate_lps || w.est_hashrate_lps || 0) : 0;
      const acc = Number(w.shares_accepted||0), rej = Number(w.shares_rejected||0);
      const rejPct = (acc + rej) > 0 ? (rej / (acc + rej)) * 100 : 0;
      const needsUpd = rej >= 5 && rejPct >= 2.0;
      if(needsUpd) anyNeedsUpd = true;
      const updBadge = '';
      return `<tr>
        <td class="mono"><strong>${w.worker||'rig'}</strong> ${online?'<span class="ch-badge ch-badge-green">En ligne</span>':'<span class="ch-badge">Hors ligne</span>'}${updBadge}</td>
        <td>${isSolo?'<span class="ch-badge ch-badge-amber">SOLO</span>':'<span class="ch-badge ch-badge-cyan">PPLNS</span>'}</td>
        <td class="mono c-cyan">${chFmtHash(hr)}</td>
        <td class="mono">${isSolo?'<span class="ch-badge ch-badge-amber">Réseau (SOLO)</span>':Number(w.current_share_diff||w.share_difficulty||64).toLocaleString()}</td>
        <td class="mono"><span class="c-green">${Number(w.shares_accepted||0).toLocaleString()}</span> / ${Number(w.shares_rejected||0)}</td>
        <td class="muted">${chAgo(w.last_seen)}</td>
      </tr>`;
    }).join('') || '<tr><td colspan="6" class="muted">Aucun worker enregistré pour cette adresse.</td></tr>';
    const ub = document.getElementById('mUpdBanner');
    if(ub) ub.style.display = anyNeedsUpd ? 'block' : 'none';

    const pays = (txs.transactions || []).filter(t => t.to === curAddr);
    document.getElementById('mPBody').innerHTML = pays.slice(0,25).map(p=>`<tr class="clickable" onclick="location.href='/explorer?q=${p.block_height}'">
      <td class="mono"><a href="/explorer?q=${p.block_height}">#${p.block_height}</a></td>
      <td><span class="ch-badge ch-badge-teal">${p.type||'Coinbase'}</span></td>
      <td class="mono c-green">+${Number(p.amount_cura||0).toFixed(4)} CURA</td>
      <td class="muted">${chAgo(p.timestamp)}</td>
    </tr>`).join('') || '<tr><td colspan="4" class="muted">Aucun paiement récent enregistré.</td></tr>';
  } catch(e){ console.error(e); }
}
loadMiner();
setInterval(loadMiner, 10000);
</script>
</body>
</html>"###;

async fn pool_page() -> impl IntoResponse {
    html_with_csp(POOL_HTML)
}

async fn explorer_page() -> impl IntoResponse {
    html_with_csp(EXPLORER_HTML)
}

async fn wallet_page() -> impl IntoResponse {
    html_with_csp(WALLET_HTML)
}



const LOGO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">
  <defs>
    <linearGradient id="bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#050b14"/>
      <stop offset="55%" stop-color="#0c2440"/>
      <stop offset="100%" stop-color="#0a4f5c"/>
    </linearGradient>
    <linearGradient id="hex" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#2dd4bf"/>
      <stop offset="50%" stop-color="#38bdf8"/>
      <stop offset="100%" stop-color="#818cf8"/>
    </linearGradient>
    <radialGradient id="core" cx="50%" cy="50%" r="50%">
      <stop offset="0%" stop-color="#a7f3d0"/>
      <stop offset="60%" stop-color="#14b8a6"/>
      <stop offset="100%" stop-color="#0369a1"/>
    </radialGradient>
    <style>
      .orbit { transform-origin: 256px 256px; animation: curaSpin 4.5s linear infinite; }
      .orbit2 { transform-origin: 256px 256px; animation: curaSpinRev 7s linear infinite; }
      .pulse { transform-origin: 256px 256px; animation: curaPulse 1.8s ease-in-out infinite; }
      @keyframes curaSpin { from { transform: rotate(0deg); } to { transform: rotate(360deg); } }
      @keyframes curaSpinRev { from { transform: rotate(360deg); } to { transform: rotate(0deg); } }
      @keyframes curaPulse { 0%,100% { transform: scale(1); opacity: 1; } 50% { transform: scale(1.22); opacity: 0.72; } }
    </style>
  </defs>
  <rect width="512" height="512" rx="112" fill="url(#bg)"/>
  <g class="orbit">
    <circle cx="256" cy="256" r="206" fill="none" stroke="#38bdf8" stroke-opacity="0.45" stroke-width="8" stroke-dasharray="28 18"/>
    <circle cx="462" cy="256" r="18" fill="#38bdf8"/>
    <circle cx="50" cy="256" r="14" fill="#2dd4bf"/>
  </g>
  <g class="orbit2">
    <circle cx="256" cy="256" r="158" fill="none" stroke="#818cf8" stroke-opacity="0.35" stroke-width="6" stroke-dasharray="16 20"/>
    <circle cx="256" cy="98" r="13" fill="#a5b4fc"/>
  </g>
  <path d="M 358 164 L 256 105 L 154 164 L 154 348 L 256 407 L 358 348" fill="none" stroke="url(#hex)" stroke-width="28" stroke-linecap="round" stroke-linejoin="round"/>
  <circle cx="256" cy="105" r="22" fill="#2dd4bf"/>
  <circle cx="154" cy="164" r="22" fill="#38bdf8"/>
  <circle cx="154" cy="348" r="22" fill="#38bdf8"/>
  <circle cx="256" cy="407" r="22" fill="#818cf8"/>
  <circle cx="358" cy="164" r="24" fill="#99f6e4"/>
  <circle cx="358" cy="348" r="24" fill="#a5b4fc"/>
  <g class="pulse">
    <circle cx="256" cy="256" r="52" fill="url(#core)"/>
    <circle cx="256" cy="256" r="22" fill="#050b14"/>
    <circle cx="256" cy="256" r="11" fill="#a7f3d0"/>
  </g>
</svg>"##;

async fn serve_logo_svg() -> impl IntoResponse {
    (
        axum::http::StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
        LOGO_SVG,
    )
}

async fn serve_miner_linux() -> impl IntoResponse {
    let candidates = [
        "/home/aque/curahash/dist/curahash-v1.1.0-linux-x86_64.tar.gz",
        "/home/aque/curahash/dist/curahash-v1.0.1-testnet-linux-x86_64.tar.gz",
        "/home/aque/curahash/dist/curahash-v0.7.0-linux-x86_64.tar.gz",
        "/home/aque/curahash/dist/curahash-v0.5.0-linux-x86_64.tar.gz",
    ];
    for p in candidates {
        if let Ok(bytes) = std::fs::read(p) {
            return (
                axum::http::StatusCode::OK,
                [
                    (axum::http::header::CONTENT_TYPE, "application/gzip"),
                    (axum::http::header::CONTENT_DISPOSITION, "attachment; filename=\"curahash-linux-x86_64.tar.gz\""),
                ],
                bytes,
            );
        }
    }
    (
        axum::http::StatusCode::NOT_FOUND,
        [
            (axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (axum::http::header::CONTENT_DISPOSITION, "inline"),
        ],
        b"miner archive not found".to_vec(),
    )
}

async fn serve_sha256sums() -> impl IntoResponse {
    let candidates = [
        "/home/aque/curahash/dist/SHA256SUMS",
        "/home/aque/curahash/dist/SHA256SUMS.txt",
    ];
    for p in candidates {
        if let Ok(txt) = std::fs::read_to_string(p) {
            return (
                axum::http::StatusCode::OK,
                [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                txt,
            );
        }
    }
    (
        axum::http::StatusCode::NOT_FOUND,
        [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "SHA256SUMS not found".to_string(),
    )
}

async fn science_page() -> impl IntoResponse {
    html_with_csp(SCIENCE_HTML)
}

async fn observatory_page() -> impl IntoResponse {
    html_with_csp(OBSERVATORY_HTML)
}

async fn api_lab_validate_pdb(body: axum::body::Bytes) -> Json<serde_json::Value> {
    const MAX_PDB_BYTES: usize = 2 * 1024 * 1024;
    if body.is_empty() || body.len() > MAX_PDB_BYTES {
        return Json(serde_json::json!({
            "valid": false,
            "error": "PDB file must be between 1 byte and 2 MiB"
        }));
    }
    let text = match std::str::from_utf8(&body) {
        Ok(s) => s,
        Err(_) => {
            return Json(serde_json::json!({
                "valid": false,
                "error": "PDB file must be valid UTF-8/ASCII text"
            }));
        }
    };
    let mut atom_count: usize = 0;
    let mut hetatm_count: usize = 0;
    let mut chains = std::collections::BTreeSet::<char>::new();
    let mut title = String::new();
    let mut pdb_id = String::new();
    let (mut sx, mut sy, mut sz) = (0.0f64, 0.0f64, 0.0f64);
    let (mut minx, mut maxx) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut miny, mut maxy) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut minz, mut maxz) = (f64::INFINITY, f64::NEG_INFINITY);

    for line in text.lines() {
        if line.starts_with("HEADER") && line.len() >= 66 && pdb_id.is_empty() {
            pdb_id = line[62..66].trim().to_string();
        } else if line.starts_with("TITLE") && line.len() > 10 && title.len() < 120 {
            let chunk = line[10..].trim();
            if !title.is_empty() {
                title.push(' ');
            }
            title.push_str(chunk);
        } else if (line.starts_with("ATOM  ") || line.starts_with("HETATM")) && line.len() >= 54 {
            let is_atom = line.starts_with("ATOM  ");
            if let (Ok(x), Ok(y), Ok(z)) = (
                line[30..38].trim().parse::<f64>(),
                line[38..46].trim().parse::<f64>(),
                line[46..54].trim().parse::<f64>(),
            ) {
                if is_atom {
                    atom_count += 1;
                    sx += x;
                    sy += y;
                    sz += z;
                    minx = minx.min(x);
                    maxx = maxx.max(x);
                    miny = miny.min(y);
                    maxy = maxy.max(y);
                    minz = minz.min(z);
                    maxz = maxz.max(z);
                    if let Some(ch) = line.as_bytes().get(21).map(|b| *b as char) {
                        if ch.is_ascii_alphanumeric() {
                            chains.insert(ch);
                        }
                    }
                } else {
                    hetatm_count += 1;
                }
            }
        }
    }
    if atom_count < 20 {
        return Json(serde_json::json!({
            "valid": false,
            "error": "Not a valid protein PDB structure (fewer than 20 valid ATOM records)"
        }));
    }
    let blake3_hex = hex::encode(blake3::hash(&body).as_bytes());
    let n = atom_count as f64;
    Json(serde_json::json!({
        "valid": true,
        "pdb_id": if pdb_id.is_empty() { "CUSTOM-PDB".to_string() } else { pdb_id },
        "title": title,
        "bytes": body.len(),
        "atom_count": atom_count,
        "hetatm_count": hetatm_count,
        "chains": chains.into_iter().map(|c| c.to_string()).collect::<Vec<_>>(),
        "center": [
            ((sx / n) * 100.0).round() / 100.0,
            ((sy / n) * 100.0).round() / 100.0,
            ((sz / n) * 100.0).round() / 100.0
        ],
        "box_size": [
            ((maxx - minx) * 10.0).round() / 10.0,
            ((maxy - miny) * 10.0).round() / 10.0,
            ((maxz - minz) * 10.0).round() / 10.0
        ],
        "blake3_hash": blake3_hex
    }))
}

async fn api_address_validate(
    axum::extract::Path(address): axum::extract::Path<String>,
) -> Json<serde_json::Value> {
    match cura_core::validate_address(&address) {
        Ok(hash20) => Json(serde_json::json!({
            "address": address,
            "valid": true,
            "hrp": "cura",
            "payload_hex": hex::encode(hash20)
        })),
        Err(e) => Json(serde_json::json!({
            "address": address,
            "valid": false,
            "error": e.to_string()
        })),
    }
}

fn tx_to_json(tx: &cura_core::Transaction, height: Option<u64>, block_hash: Option<String>, ts: Option<u64>, confirmations: u64, status: &str) -> serde_json::Value {
    let (kind, to, amount_mol) = match &tx.payload {
        cura_core::TxPayload::Transfer { to, amount_mol } => ("Transfer", to.clone(), *amount_mol),
        cura_core::TxPayload::SubmitCampaign { target_id, deposit_mol, .. } => ("SubmitCampaign", target_id.clone(), *deposit_mol),
        cura_core::TxPayload::VoteCampaign { target_id, weight_mol } => ("VoteCampaign", target_id.clone(), *weight_mol),
    };
    serde_json::json!({
        "txid": tx.txid_hex(),
        "status": status,
        "confirmations": confirmations,
        "block_height": height,
        "block_hash": block_hash,
        "timestamp": ts,
        "type": kind,
        "from": tx.from,
        "to": to,
        "amount_mol": amount_mol,
        "amount_cura": (amount_mol as f64) / (MOL_PER_CURA as f64),
        "fee_mol": tx.fee_mol,
        "fee_cura": (tx.fee_mol as f64) / (MOL_PER_CURA as f64),
        "nonce": tx.nonce,
        "chain_id": tx.chain_id
    })
}

async fn api_tx_by_hash(
    State(st): State<Arc<AppState>>,
    axum::extract::Path(hash): axum::extract::Path<String>,
) -> impl IntoResponse {
    let h = hash.to_lowercase();
    let c = st.chain.read().await;
    let tip_h = c.blocks.last().map(|b| b.header.height).unwrap_or(0);
    for b in c.blocks.iter().rev() {
        for tx in &b.transactions {
            if tx.txid_hex() == h {
                let conf = tip_h.saturating_sub(b.header.height) + 1;
                return (
                    axum::http::StatusCode::OK,
                    Json(tx_to_json(tx, Some(b.header.height), Some(b.header.block_hash_hex()), Some(b.header.timestamp), conf, "confirmed")),
                );
            }
        }
    }
    for tx in &c.mempool {
        if tx.txid_hex() == h {
            return (
                axum::http::StatusCode::OK,
                Json(tx_to_json(tx, None, None, None, 0, "mempool")),
            );
        }
    }
    (
        axum::http::StatusCode::NOT_FOUND,
        Json(serde_json::json!({ "error": "transaction not found", "txid": h })),
    )
}

async fn api_block_by_id(
    State(st): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> impl IntoResponse {
    let c = st.chain.read().await;
    let tip_h = c.blocks.last().map(|b| b.header.height).unwrap_or(0);
    let found = if let Ok(height) = id.parse::<u64>() {
        c.blocks.iter().find(|b| b.header.height == height)
    } else {
        let low = id.to_lowercase();
        c.blocks.iter().find(|b| b.header.block_hash_hex() == low)
    };
    match found {
        Some(b) => {
            let conf = tip_h.saturating_sub(b.header.height) + 1;
            let bhash = b.header.block_hash_hex();
            let txs: Vec<_> = b.transactions.iter()
                .map(|tx| tx_to_json(tx, Some(b.header.height), Some(bhash.clone()), Some(b.header.timestamp), conf, "confirmed"))
                .collect();
            let payouts: Vec<_> = b.coinbase_payouts.iter().map(|p| serde_json::json!({
                "address": p.address,
                "amount_mol": p.amount_mol,
                "amount_cura": (p.amount_mol as f64) / (MOL_PER_CURA as f64)
            })).collect();
            (
                axum::http::StatusCode::OK,
                Json(serde_json::json!({
                    "height": b.header.height,
                    "hash": bhash,
                    "prev_hash": hex::encode(b.header.prev_hash),
                    "merkle_root": hex::encode(b.header.merkle_root),
                    "timestamp": b.header.timestamp,
                    "difficulty": b.header.difficulty,
                    "confirmations": conf,
                    "miner": b.header.miner_address,
                    "reward_cura": (block_reward_mol(b.header.height) as f64) / (MOL_PER_CURA as f64),
                    "nonce": b.header.nonce,
                    "target_id": b.header.target_id,
                    "affinity_mkcal": b.header.affinity_mkcal,
                    "affinity_kcal": (b.header.affinity_mkcal as f64) / 1000.0,
                    "formula": b.candidate.as_ref().map(|x| x.formula.clone()).unwrap_or_default(),
                    "ligand_hash": b.candidate.as_ref().map(|x| hex::encode(x.ligand_hash)).unwrap_or_default(),
                    "algorithm": if b.header.height >= V3_ACTIVATION_HEIGHT { "MolHash-V3 (68.7B)" } else { "MolHash-V2 (1.07B)" },
                    "tx_count": txs.len(),
                    "transactions": txs,
                    "coinbase_payouts": payouts
                })),
            )
        }
        None => (
            axum::http::StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "block not found", "id": id })),
        ),
    }
}

async fn api_address_txs(
    State(st): State<Arc<AppState>>,
    axum::extract::Path(address): axum::extract::Path<String>,
) -> Json<serde_json::Value> {
    let c = st.chain.read().await;
    let tip_h = c.blocks.last().map(|b| b.header.height).unwrap_or(0);
    let mut history: Vec<serde_json::Value> = Vec::new();
    let mut total_received_mol: u128 = 0;
    let mut total_sent_mol: u128 = 0;
    let mut total_fees_mol: u128 = 0;
    let mut total_mining_count: u64 = 0;
    let mut total_count: u64 = 0;
    for tx in &c.mempool {
        let is_to = match &tx.payload {
            cura_core::TxPayload::Transfer { to, .. } => to == &address,
            _ => false,
        };
        if tx.from == address || is_to {
            history.push(tx_to_json(tx, None, None, None, 0, "mempool"));
        }
    }
    for b in c.blocks.iter().rev() {
        let conf = tip_h.saturating_sub(b.header.height) + 1;
        let bhash = b.header.block_hash_hex();
        for tx in &b.transactions {
            let (is_to, transfer_amt) = match &tx.payload {
                cura_core::TxPayload::Transfer { to, amount_mol } => (to == &address, *amount_mol as u128),
                _ => (false, 0u128),
            };
            let is_from = tx.from == address;
            if is_from {
                total_sent_mol += transfer_amt;
                total_fees_mol += tx.fee_mol as u128;
            }
            if is_to {
                total_received_mol += transfer_amt;
            }
            if is_from || is_to {
                total_count += 1;
                if history.len() < 500 {
                    history.push(tx_to_json(tx, Some(b.header.height), Some(bhash.clone()), Some(b.header.timestamp), conf, "confirmed"));
                }
            }
        }
        for (idx, p) in b.coinbase_payouts.iter().enumerate() {
            if p.address == address {
                total_received_mol += p.amount_mol as u128;
                total_mining_count += 1;
                total_count += 1;
                if history.len() < 500 {
                    history.push(serde_json::json!({
                        "txid": format!("coinbase:{}:{}", b.header.height, idx),
                        "status": "confirmed",
                        "confirmations": conf,
                        "block_height": b.header.height,
                        "block_hash": bhash,
                        "timestamp": b.header.timestamp,
                        "type": "Coinbase",
                        "from": "COINBASE",
                        "to": p.address,
                        "amount_mol": p.amount_mol,
                        "amount_cura": (p.amount_mol as f64) / (MOL_PER_CURA as f64),
                        "fee_mol": 0,
                        "fee_cura": 0.0
                    }));
                }
            }
        }
    }
    let bal = c.state.balance_of(&address);
    let nonce = c.state.nonce_of(&address);
    Json(serde_json::json!({
        "address": address,
        "balance_mol": bal,
        "balance_cura": (bal as f64) / (MOL_PER_CURA as f64),
        "nonce": nonce,
        "count": history.len(),
        "total_count": total_count,
        "total_mining_count": total_mining_count,
        "total_received_mol": total_received_mol,
        "total_received_cura": (total_received_mol as f64) / (MOL_PER_CURA as f64),
        "total_sent_mol": total_sent_mol,
        "total_sent_cura": (total_sent_mol as f64) / (MOL_PER_CURA as f64),
        "total_fees_cura": (total_fees_mol as f64) / (MOL_PER_CURA as f64),
        "transactions": history
    }))
}

async fn api_txs_recent(State(st): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let c = st.chain.read().await;
    let tip_h = c.blocks.last().map(|b| b.header.height).unwrap_or(0);
    let mut items: Vec<serde_json::Value> = Vec::new();
    for tx in &c.mempool {
        items.push(tx_to_json(tx, None, None, None, 0, "mempool"));
    }
    for b in c.blocks.iter().rev() {
        let conf = tip_h.saturating_sub(b.header.height) + 1;
        let bhash = b.header.block_hash_hex();
        for tx in &b.transactions {
            items.push(tx_to_json(tx, Some(b.header.height), Some(bhash.clone()), Some(b.header.timestamp), conf, "confirmed"));
        }
        for (idx, p) in b.coinbase_payouts.iter().enumerate() {
            items.push(serde_json::json!({
                "txid": format!("cb_{}_{}", b.header.height, idx),
                "status": "confirmed",
                "confirmations": conf,
                "block_height": b.header.height,
                "block_hash": bhash,
                "timestamp": b.header.timestamp,
                "type": "Coinbase",
                "from": "COINBASE",
                "to": p.address,
                "amount_mol": p.amount_mol,
                "amount_cura": (p.amount_mol as f64) / (MOL_PER_CURA as f64),
                "fee_mol": 0,
                "fee_cura": 0.0
            }));
            if items.len() >= 30 {
                break;
            }
        }
        if items.len() >= 30 {
            break;
        }
    }
    Json(serde_json::json!({ "mempool_count": c.mempool.len(), "transactions": items }))
}

const SITE_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>CuraHash — Recherche Médicale Décentralisée (Antibiorésistance, Cancer, Alzheimer, Parkinson)</title>
<meta name="description" content="CuraHash est un réseau scientifique décentralisé (Proof-of-Useful-Work) qui transforme la puissance GPU en criblage moléculaire in silico ouvert (MolHash-V3, AutoDock Vina 1.2.7, Vinardo, RDKit) pour la recherche contre l'antibiorésistance, le cancer, Alzheimer et Parkinson.">
<meta name="keywords" content="CuraHash, Proof of Useful Work, recherche médicale décentralisée, docking moléculaire, AutoDock Vina, cancer, Alzheimer, Parkinson, antibiorésistance, science ouverte, in silico">
<link rel="canonical" href="https://curahash.be/">
<meta property="og:type" content="website">
<meta property="og:url" content="https://curahash.be/">
<meta property="og:title" content="CuraHash — Recherche Médicale Décentralisée par Proof-of-Useful-Work">
<meta property="og:description" content="Criblage moléculaire 3D ouvert et vérifiable (AutoDock Vina 1.2.7 + RDKit) : antibiorésistance en cours, campagnes Cancer, Alzheimer et Parkinson calibrées (10/10 HOLO < 1,50 Å).">
<script type="application/ld+json">
{"@context":"https://schema.org","@type":"ResearchProject","name":"CuraHash","url":"https://curahash.be","description":"Réseau scientifique décentralisé de criblage moléculaire in silico (Proof-of-Useful-Work) dédié à la recherche ouverte contre l'antibiorésistance, le cancer, la maladie d'Alzheimer et la maladie de Parkinson.","sameAs":["https://github.com/Curahash/curahash"]}
</script>
<link rel="stylesheet" href="/theme.css">
<script src="/3dmol-min.js" defer></script>
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-brand-tag">Testnet</span>
    </a>
    <div class="ch-links" id="chNavLinks"><a href="/" class="active">Accueil</a><a href="/pool" class="">Minage</a><a href="/blocks" class="">Blocs</a><a href="/explorer" class="">Explorateur</a><a href="/science" class="">Science</a><a href="/research-observatory" class="">Observatory</a><a href="/wallet" class="">Wallet</a><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Docs</a><a href="#contact" onclick="openChContact(event)">Contact</a></div>
    <div class="ch-nav-right">
      <div class="ch-net-pill" id="chNetPill"><span class="ch-dot"></span><span class="mono" id="chNavHeight">Testnet Live</span></div>
      <div class="ch-lang">
        <button class="ch-lang-btn active" data-lang="fr" onclick="window.__chSetLang&&window.__chSetLang('fr')">FR</button>
        <button class="ch-lang-btn" data-lang="en" onclick="window.__chSetLang&&window.__chSetLang('en')">EN</button>
      </div>
      <a class="ch-btn ch-btn-primary ch-nav-cta" href="/pool">Start Mining</a>
      <button class="ch-nav-burger" aria-label="Menu" onclick="document.getElementById('chNavLinks').classList.toggle('open')">&#9776;</button>
    </div>
  </nav>
</header>
<div id="ch-node-update-banner" style="background:linear-gradient(90deg,rgba(245,158,11,.18),rgba(239,68,68,.16),rgba(245,158,11,.18));border-bottom:1px solid rgba(245,158,11,.45);color:#fef3c7;padding:10px 16px;font-size:13px;line-height:1.45;text-align:center;">
  <div style="max-width:1200px;margin:0 auto;display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:8px 14px;">
    <span style="background:#f59e0b;color:#0b1120;font-weight:800;padding:2px 8px;border-radius:999px;font-size:11px;letter-spacing:.04em;">NODE OPERATORS / OPÉRATEURS DE NŒUDS</span>
    <span><strong>Rotation des maladies active (#2120+ · Cancer → Alzheimer → Parkinson → AMR) :</strong> mettez à jour votre nœud (<code style="background:rgba(15,23,42,.7);padding:2px 6px;border-radius:4px;color:#fde68a;">git pull &amp;&amp; cargo build --release --bin cura-node</code>) · <em>Node operators: please rebuild cura-node to stay synced.</em> <span style="color:#86efac;font-weight:600;">Miners v1.1.0: NO update needed / Mineurs : aucune MAJ requise.</span></span>
  </div>
</div>

<!-- Hero with Live Interactive 3D Molecular Visualization -->
<section class="ch-hero">
  <div class="ch-hero-inner">
    <div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin-bottom:10px">
        <span class="ch-badge ch-badge-green" id="heroSeasonBadge"><span class="ch-dot"></span> Public Testnet V3 · Isolated from V2</span>
        <span class="ch-badge ch-badge-purple mono">ENGINE VERSION: MOLHASH-V3</span>
      </div>
      <h1>CuraHash — Decentralized Scientific Computing for Molecular Discovery</h1>
      <p class="ch-hero-sub">
        An open-source Proof-of-Useful-Work blockchain transforming distributed computing into reproducible molecular screening.
      </p>
      <div class="ch-hero-cta">
        <a class="ch-btn ch-btn-primary" href="/pool">Start Mining</a>
        <a class="ch-btn ch-btn-teal" href="/science">Scientific Explorer</a>
        <a class="ch-btn" href="/research-observatory">Research Observatory</a>
      </div>
      <p class="small muted" style="margin-top:12px;border-left:2px solid rgba(155,124,255,.55);padding-left:10px">
        Computational predictions are not proof of biological activity. Experimental validation is required.
      </p>
    </div>

    <div class="ch-mol-stage">
      <div class="ch-mol-canvas" id="hero3d">
        <div id="hero3dFallback" style="position:absolute;inset:0;display:flex;align-items:center;justify-content:center;color:var(--muted);font-size:12.5px">
          Chargement de la structure 3D certifiée…
        </div>
      </div>
      <div class="ch-mol-bar">
        <span class="mono" id="heroMolLabel">AutoDock Vina 1.2.7 · 3D Live</span>
        <div style="display:flex;gap:8px;align-items:center">
          <span class="ch-badge ch-badge-purple mono" id="heroMolScore">—</span>
          <a class="small" href="/science">Explorateur 3D →</a>
        </div>
      </div>
    </div>
  </div>
</section>

<main class="wrap">
  <!-- 6 Live Network Indicators (100% Real APIs) -->
  <div class="ch-kpi-grid ch-kpi-grid-6">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Network Hashrate</div><div class="ch-kpi-val c-cyan" id="kHash">Loading…</div><div class="ch-kpi-sub" id="kNodes">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Active Miners</div><div class="ch-kpi-val" id="kMiners">—</div><div class="ch-kpi-sub">PPLNS &amp; SOLO</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Active Workers</div><div class="ch-kpi-val c-blue" id="kWorkers">—</div><div class="ch-kpi-sub">Rigs GPU / CPU</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocks Mined</div><div class="ch-kpi-val" id="kHeight">—</div><div class="ch-kpi-sub" id="kDiff">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Docking Certified</div><div class="ch-kpi-val c-green" id="kCert">—</div><div class="ch-kpi-sub" id="kCertSub">AutoDock Vina 1.2.7</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Total Rewards</div><div class="ch-kpi-val c-purple" id="kSupply">—</div><div class="ch-kpi-sub">10 CURA / bloc</div></div>
  </div>

  <!-- HOW CURAHASH WORKS (4 Pillars & 4 Steps) -->
  <div class="ch-section-head">
    <h2>HOW CURAHASH WORKS</h2>
    <span class="small muted">4 Pillars · Decentralized GPU Mining · Deterministic Computation · Independent Validation · Open Results</span>
  </div>
  <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(230px,1fr));gap:14px">
    <div class="ch-step-card">
      <div class="ch-step-num c-blue">01 · MINING</div>
      <h3>Decentralized GPU Mining</h3>
      <p>Les mineurs GPU et CPU explorent des espaces moléculaires (SOLO ou PPLNS) directement sur n'importe quel nœud complet égal, sans pool centralisée.</p>
    </div>
    <div class="ch-step-card">
      <div class="ch-step-num c-cyan">02 · COMPUTATIONAL SCREENING</div>
      <h3>Deterministic Molecular Computation</h3>
      <p>Le moteur <strong>MolHash-V3</strong> (68,7 milliards de combinaisons) évalue chaque candidat de façon bit-à-bit reproductible dans de vraies poches 3D RCSB PDB.</p>
    </div>
    <div class="ch-step-card">
      <div class="ch-step-num c-purple">03 · SCIENTIFIC CERTIFICATION</div>
      <h3>Independent Scientific Validation</h3>
      <p>Le certifieur hors chaîne vérifie chaque candidat par <strong>AutoDock Vina 1.2.7</strong> (3 seeds), <strong>Vinardo</strong>, contrôles positifs HOLO, decoys appariés et filtres <strong>RDKit</strong>.</p>
    </div>
    <div class="ch-step-card">
      <div class="ch-step-num c-green">04 · SCIENTIFIC PUBLICATION</div>
      <h3>Open Scientific Results</h3>
      <p>Toutes les données reproductibles (<code>.SDF</code> 3D, FAIR JSON, CSV, InChIKey, protocoles) sont publiées librement pour les laboratoires et la communauté.</p>
    </div>
  </div>

  <!-- Research Programs (Multi-Disease Roadmap with Honest Statuses) -->
  <section class="ch-card" style="margin-top:24px">
    <div class="ch-card-head">
      <div>
        <h2 class="ch-card-title">Research Programs &amp; Homologated Target Panels</h2>
        <div class="small muted">Statut réel vérifié par contrôles positifs structuraux HOLO (AutoDock Vina 1.2.7, 3 seeds, RMSD &lt; 2,0 Å)</div>
      </div>
      <span class="ch-badge ch-badge-green">10/10 + 10/10 HOLO PASSED</span>
    </div>
    <div class="ch-grid-2" style="gap:14px">
      <div class="ch-step-card" style="margin:0">
        <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px">
          <span class="ch-step-num c-green" style="margin:0">ANTIMICROBIAL &amp; ANTIVIRAL</span>
          <span class="ch-badge ch-badge-green">ACTIVE</span>
        </div>
        <h3>Antimicrobial &amp; Antiviral Research (WHO Priority)</h3>
        <p style="margin-bottom:8px"><strong>10/10 structural positive controls passed</strong> (<code>0,373–1,742 Å</code>) : <code>3QGT</code> (PfDHFR), <code>7RM2</code> (SARS-CoV-2 Mpro), <code>7UT5</code> (DHODH), <code>3G7E</code>, <code>4K4O</code>, <code>5MMN</code> (DNA Gyrase B), <code>4CUZ</code> (FabI), <code>4TZK</code> (InhA), <code>3UHM</code> (LpxC), <code>2UV0</code> (LasR).</p>
        <a class="small" href="/science">Inspecter le panel V3 &amp; les candidats →</a>
      </div>
      <div class="ch-step-card" style="margin:0">
        <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px">
          <span class="ch-step-num c-purple" style="margin:0">ONCOLOGY</span>
          <span class="ch-badge ch-badge-green">ACTIVE</span>
        </div>
        <h3>Oncology Research (Cancer)</h3>
        <p style="margin-bottom:0">4 cibles humaines homologuées par redocking HOLO (<code>&lt; 1,50 Å</code>) en rotation active : <strong>BRAF V600E</strong> (<code>3OG7</code>, <code>0,56 Å</code>), <strong>BCR-ABL1</strong> (<code>2HYY</code>, <code>0,78 Å</code>), <strong>ERα</strong> (<code>3ERT</code>, <code>1,16 Å</code>), <strong>PARP1</strong> (<code>5DS3</code>, <code>1,46 Å</code>).</p>
      </div>
      <div class="ch-step-card" style="margin:0">
        <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px">
          <span class="ch-step-num c-cyan" style="margin:0">NEURODEGENERATION</span>
          <span class="ch-badge ch-badge-green">ACTIVE</span>
        </div>
        <h3>Alzheimer's Research</h3>
        <p style="margin-bottom:0">3 cibles humaines homologuées HOLO (<code>&lt; 1,20 Å</code>) : <strong>AChE</strong> (<code>4EY7</code> Donépézil <code>0,50 Å</code> &amp; <code>4EY6</code> Galantamine <code>0,77 Å</code>) et <strong>BACE1</strong> (<code>2ZJM</code>, <code>1,15 Å</code>).</p>
      </div>
      <div class="ch-step-card" style="margin:0">
        <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px">
          <span class="ch-step-num c-blue" style="margin:0">NEURODEGENERATION</span>
          <span class="ch-badge ch-badge-green">ACTIVE</span>
        </div>
        <h3>Parkinson's Research</h3>
        <p style="margin-bottom:0">3 cibles humaines homologuées HOLO (<code>&lt; 1,40 Å</code>) : <strong>MAO-B</strong> (<code>4A79</code> <code>0,73 Å</code> &amp; <code>2V5Z</code> Safinamide <code>1,39 Å</code>) et <strong>Dopamine D3R</strong> (<code>3PBL</code>, <code>1,27 Å</code>).</p>
      </div>
    </div>
    <div style="display:flex;gap:10px;flex-wrap:wrap;align-items:center;margin-top:14px;padding-top:12px;border-top:1px solid rgba(148,163,184,.16)">
      <span class="small muted"><strong>Expansion future (architecture prête) :</strong></span>
      <span class="ch-badge">ALS / SLA · PLANNED</span>
      <span class="ch-badge">Huntington · PLANNED</span>
      <span class="ch-badge">Rare Diseases · PLANNED</span>
      <span class="ch-badge ch-badge-amber">V2 Historical Archive · ISOLATED</span>
    </div>
    <p class="small muted" style="margin:12px 0 0;line-height:1.5">
      <strong>Transparence :</strong> <code>MolHash-V2</code> est conservé comme archive historique distincte ; <code>MolHash-V3</code> est le moteur expérimental actuel du Public Testnet V3 (isolé de V2). <strong>Computational predictions are not proof of biological activity. Experimental validation is required.</strong>
    </p>
  </section>

  <!-- Live Network Activity: Recent Blocks + Certified Molecules -->
  <div class="ch-grid-2" style="margin-top:24px">
    <section class="ch-card">
      <div class="ch-card-head">
        <h2 class="ch-card-title">Derniers Blocs Validés</h2>
        <a class="small" href="/blocks">Tous les blocs →</a>
      </div>
      <div class="ch-table-wrap">
        <table class="ch-table">
          <thead><tr><th>Bloc</th><th>Mode</th><th>Cible PDB</th><th>Affinité</th><th>Âge</th></tr></thead>
          <tbody id="homeBlocks"><tr><td colspan="5" class="muted">Loading…</td></tr></tbody>
        </table>
      </div>
    </section>

    <section class="ch-card">
      <div class="ch-card-head">
        <h2 class="ch-card-title">Candidats Moléculaires 3D (Vina 1.2.7)</h2>
        <a class="small" href="/science">Ouvrir en 3D →</a>
      </div>
      <div class="ch-table-wrap">
        <table class="ch-table">
          <thead><tr><th>Cible</th><th>Score Vina</th><th>Famille</th><th>Statut</th></tr></thead>
          <tbody id="homeMols"><tr><td colspan="4" class="muted">Loading…</td></tr></tbody>
        </table>
      </div>
    </section>
  </div>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <div class="ch-brand" style="margin-bottom:10px"><img src="/logo.svg" alt="CuraHash"><span>CuraHash</span></div>
      <p class="small muted" style="margin:0;max-width:340px">
        CuraHash — Decentralized Computing for Scientific Discovery. Proof-of-Useful-Work blockchain transforming distributed GPU power into deterministic, verifiable molecular docking research.
      </p>
    </div>
    <div>
      <h4>Infrastructure</h4>
      <ul>
        <li><a href="/pool">Mining Pool (PPLNS &amp; SOLO)</a></li>
        <li><a href="/blocks">Blocs Minés</a></li>
        <li><a href="/explorer">Explorateur Blockchain</a></li>
        <li><a href="/wallet">Web Wallet Non-Custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Scientific Research Explorer</a></li>
        <li><a href="/api/certified.sdf">Export Multi-SDF 3D</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR JSON</a></li>
        <li><a href="/api/info">API Publique (/api/info)</a></li>
      </ul>
    </div>
    <div>
      <h4>Communauté &amp; Contact</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub &amp; Documentation</a></li>
        <li><a href="https://github.com/Curahash/curahash/releases" target="_blank" rel="noopener">Téléchargements Binaires</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord Officiel</a></li>
        <li><a href="#contact" onclick="openChContact(event)">Contact &amp; Support</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Open-Source Protocol · MolHash-V3 + AutoDock Vina 1.2.7 + RDKit</span>
    <span class="mono">In-silico computational research · Not clinically validated medicines</span>
  </div>
</footer>
<div id="chContactModal" style="display:none;position:fixed;inset:0;z-index:9999;background:rgba(2,6,23,.78);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;" onclick="if(event.target===this)closeChContact()">
  <div style="background:#0f172a;border:1px solid rgba(56,189,248,.35);border-radius:16px;max-width:480px;width:100%;padding:24px;color:#e2e8f0;box-shadow:0 24px 60px rgba(0,0,0,.6);">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:19px;color:#f8fafc;">Contact CuraHash</h3>
      <button type="button" onclick="closeChContact()" style="background:none;border:none;color:#94a3b8;font-size:22px;cursor:pointer;line-height:1;">&times;</button>
    </div>
    <p style="margin:0 0 14px;font-size:13px;color:#94a3b8;">Laboratoire, chercheur, mineur, opérateur de nœud ou partenaire ? Votre message arrive directement dans notre boîte privée CuraHash.</p>
    <form id="chContactForm" onsubmit="submitChContact(event)" style="display:flex;flex-direction:column;gap:10px;">
      <input type="text" id="chCName" required maxlength="100" placeholder="Votre nom / Name" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="email" id="chCEmail" required maxlength="150" placeholder="Votre email / Your email" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="text" id="chCOrg" maxlength="120" placeholder="Laboratoire / Organisation (optionnel)" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <select id="chCSubject" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
        <option value="Lab / Academic Collaboration">Laboratoire / Recherche scientifique</option>
        <option value="Mining / Node Support">Minage / Opérateur de nœud</option>
        <option value="Exchange / Partnership">Exchange / Partenariat</option>
        <option value="Bug / Security">Bug / Sécurité</option>
        <option value="Other">Autre / Other</option>
      </select>
      <input type="text" id="chCHp" autocomplete="off" tabindex="-1" style="display:none;" aria-hidden="true">
      <textarea id="chCMsg" required rows="4" maxlength="3000" placeholder="Votre message..." style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;resize:vertical;"></textarea>
      <div id="chCStatus" style="font-size:13px;min-height:18px;"></div>
      <button type="submit" id="chCBtn" style="background:linear-gradient(90deg,#06b6d4,#10b981);color:#04111d;font-weight:700;border:none;border-radius:10px;padding:11px 16px;font-size:14px;cursor:pointer;">Envoyer / Send Message</button>
    </form>
  </div>
</div>
<script>
function openChContact(e){if(e)e.preventDefault();var m=document.getElementById('chContactModal');if(m)m.style.display='flex';}
function closeChContact(){var m=document.getElementById('chContactModal');if(m)m.style.display='none';}
async function submitChContact(e){
  e.preventDefault();
  var btn=document.getElementById('chCBtn'), st=document.getElementById('chCStatus');
  btn.disabled=true; st.style.color='#38bdf8'; st.textContent='Envoi en cours...';
  try{
    var r=await fetch('/api/contact',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({
      name:document.getElementById('chCName').value.trim(),
      email:document.getElementById('chCEmail').value.trim(),
      organization:(document.getElementById('chCOrg')?document.getElementById('chCOrg').value.trim():''),
      subject:document.getElementById('chCSubject').value,
      message:document.getElementById('chCMsg').value.trim(),
      website:document.getElementById('chCHp').value
    })});
    var d=await r.json();
    if(r.ok && d.ok){
      st.style.color='#34d399'; st.textContent='Message envoyé avec succès ! Nous vous répondrons rapidement.';
      document.getElementById('chContactForm').reset();
      setTimeout(closeChContact, 1800);
    }else{
      st.style.color='#f87171'; st.textContent=d.error||'Erreur lors de l envoi.';
    }
  }catch(_){st.style.color='#f87171'; st.textContent='Erreur réseau, réessayez.';}
  btn.disabled=false;
}
</script>
<script src="/i18n.js"></script>
<script>
(function(){
  window.chFmtHash = function(h){
    h = Number(h||0);
    if(!isFinite(h) || h<=0) return '0 mol/s';
    if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
    if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
    if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
    return Math.round(h)+' mol/s';
  };
  window.chShort = function(s, a, b){
    if(!s) return '—'; s = String(s);
    a = a||10; b = b||6;
    return s.length <= a+b+3 ? s : s.slice(0,a)+'…'+s.slice(-b);
  };
  window.chAgo = function(ts){
    if(!ts) return '—';
    const d = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
    if(d < 60) return d+'s';
    if(d < 3600) return Math.floor(d/60)+'m '+ (d%60)+'s';
    if(d < 86400) return Math.floor(d/3600)+'h';
    return Math.floor(d/86400)+'j';
  };
  window.chCopy = function(txt, btn){
    navigator.clipboard.writeText(txt).then(function(){
      if(!btn) return;
      const old = btn.textContent; btn.textContent = 'Copié ✓';
      setTimeout(function(){ btn.textContent = old; }, 1400);
    });
  };
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el = document.getElementById('chNavHeight');
    if(el && d && d.height != null) el.textContent = 'Testnet #' + Number(d.height).toLocaleString();
  }).catch(()=>{});

  // 100% Complete Bidirectional FR <-> EN Switcher (instant, zero-freeze, covers static + dynamic + placeholders)
  const CH_FR_TO_EN = {
    // Nav & Footer
    "Accueil":"Home","Minage":"Mining","Blocs":"Blocks","Explorateur":"Explorer","Science":"Science","Wallet":"Wallet",
    "Commencer à miner":"Start Mining","Explorer les Résultats Scientifiques":"Explore Scientific Results",
    "Blocs Minés":"Mined Blocks","Explorateur Blockchain":"Blockchain Explorer","Web Wallet Non-Custodial":"Non-Custodial Web Wallet",
    "Science & Données":"Science & Data","Export Multi-SDF 3D":"Multi-SDF 3D Export","Bundle FAIR JSON":"FAIR JSON Bundle",
    "API Publique (/api/info)":"Public API (/api/info)","Communauté & Contact":"Community & Contact",
    "Discord Officiel":"Official Discord","GitHub & Documentation":"GitHub & Documentation",
    "Téléchargements Binaires":"Binary Downloads","Contact & Support":"Contact & Support",
    // Home (/)
    "Comment fonctionne le Proof-of-Useful-Work CuraHash":"How CuraHash Proof-of-Useful-Work Works",
    "Puissance de calcul distribuée":"Distributed Computing Power",
    "Les mineurs GPU et CPU rejoignent le réseau en mode SOLO ou PPLNS directement sur n'importe quel nœud complet, sans infrastructure centralisée.":"GPU and CPU miners join the network in SOLO or PPLNS mode directly on any full node, without centralized pool infrastructure.",
    "Docking moléculaire déterministe":"Deterministic Molecular Docking",
    "Chaque hash évalue des ligands contre 10 cibles biologiques PDB réelles (MolHash-V3), puis les meilleurs candidats sont recertifiés en 3D par AutoDock Vina 1.2.7 et RDKit.":"Every hash evaluates ligands against 10 real RCSB PDB biological targets (MolHash-V3), then top candidates are independently recertified in 3D by AutoDock Vina 1.2.7 and RDKit.",
    "Résultats ouverts et vérifiables":"Open & Verifiable Results",
    "Les molécules candidates, scores d'affinité, filtres médicinaux (PAINS, Brenk, Lipinski) et structures 3D (.SDF / FAIR JSON) sont publiés librement pour la recherche.":"Candidate molecules, binding affinity scores, medicinal chemistry filters (PAINS, Brenk, Lipinski) and 3D structures (.SDF / FAIR JSON) are openly published for research.",
    "Derniers Blocs Validés":"Latest Validated Blocks","Tous les blocs →":"All blocks →",
    "Candidats Moléculaires 3D (Vina 1.2.7)":"3D Molecular Candidates (Vina 1.2.7)","Ouvrir en 3D →":"Open in 3D →",
    "Explorateur 3D →":"3D Explorer →","10 CURA / bloc":"10 CURA / block","Rigs GPU / CPU":"GPU / CPU Rigs",
    "Chargement de la structure 3D certifiée…":"Loading certified 3D structure…",
    "Mineur / Pool":"Miner / Pool","Cible":"Target","Affinité":"Affinity","Âge":"Age","Cible PDB":"PDB Target",
    "Famille":"Family","Score Vina":"Vina Score","Statut":"Status","Certifiée":"Certified","Analysée":"Analyzed",
    // Pool (/pool)
    "Nœud complet & pool intégrée · PPLNS (frais 2 % Pot de Listing) & SOLO simultané · Sans serveur central":"Full node & built-in pool · Simultaneous PPLNS (2% Listing Treasury fee) & SOLO · Zero central server",
    "Mes Stats":"My Stats","Hashrate Réseau":"Network Hashrate","Hashrate Pool":"Pool Hashrate",
    "Mineurs / Workers":"Miners / Workers","Connectés en direct":"Connected live","Difficulté Réseau":"Network Difficulty",
    "Blocs PPLNS":"PPLNS Blocks","Blocs SOLO":"SOLO Blocks","Récompense / Temps":"Reward / Block Time",
    "Cible ~60 s":"Target ~60 s","Pot de Listing (2 %)":"Listing Treasury (2%)",
    "Fin du Testnet & Mainnet :":"Testnet End & Mainnet:",
    "20 000 blocs ou 27 janvier 2027 · 1 % Mainnet (210 000 CURA) distribués au prorata · Snapshot annoncé 72 h avant":"20,000 blocks or January 27, 2027 · 1% Mainnet (210,000 CURA) distributed pro-rata · Snapshot announced 72h in advance",
    "Évolution du Hashrate":"Hashrate Evolution","Données réelles":"Real live data","Difficulté":"Difficulty","7J":"7D",
    "Production de Blocs (PPLNS vs SOLO)":"Block Production (PPLNS vs SOLO)","25 derniers blocs · Intervalles & mode":"Last 25 blocks · Intervals & mode",
    "Minage PPLNS (Recommandé)":"PPLNS Mining (Recommended)","Fenêtre 500 shares · Frais 2 %":"500-share window · 2% fee",
    "Paiements proportionnels directs dans la coinbase de chaque bloc PPLNS trouvé.":"Direct proportional payouts in the coinbase of every PPLNS block found.",
    "Minage SOLO Direct":"Direct SOLO Mining","100 % du bloc · 0 % frais":"100% of block · 0% fee",
    "Info Réseau :":"Network Notice:",
    "le minage":"SOLO mining","va prochainement passer":"will soon transition to","en local sur votre propre PC":"local mode on your own PC",
    "(via votre propre":"(via your own","connecté en P2P) afin de renforcer et décentraliser le réseau CuraHash.":"connected over P2P) to strengthen and decentralize the CuraHash network.",
    "Minez en SOLO directement sur votre nœud local (":"Mine SOLO directly on your local node (",
    "Binaires officiels (Linux x86_64 CUDA/OpenCL/CPU) :":"Official binaries (Linux x86_64 CUDA/OpenCL/CPU):",
    "· Port P2P":"· P2P Port","Télécharger cura-miner (.tar.gz)":"Download cura-miner (.tar.gz)","Télécharger cura-node (GitHub) ↗":"Download cura-node (GitHub) ↗",
    "Workers Connectés":"Connected Workers","Worker ↕":"Worker ↕","Adresse ↕":"Address ↕","Mode":"Mode",
    "Hashrate ↕":"Hashrate ↕","Diff Share":"Share Diff","Shares OK / Rej ↕":"Shares OK / Rej ↕","Dernière activité":"Last seen",
    "Réseau (SOLO)":"Network (SOLO)","À jour":"Up to date","⚠ MAJ requise":"⚠ Update needed",
    "Historique des Blocs & Récompenses":"Block & Reward History","Bloc":"Block","Mineur":"Miner","Récompense":"Reward",
    "Copier":"Copy","Aucun worker actif.":"No active workers.","Collecte des mesures réelles en cours…":"Collecting live measurements…",
    "Collecte de la difficulté…":"Collecting difficulty data…",
    // Miner (/miner)
    "Statistiques Mineur":"Miner Statistics","Saisis ton adresse cura1… ci-dessous":"Enter your cura1… address below",
    "Afficher":"Show","⚠ Mise à jour du mineur recommandée":"⚠ Miner update recommended",
    "Un de vos workers a un taux de shares rejetés élevé (ancienne version de":"One of your workers has a high rejected share rate (outdated version of",
    "). Téléchargez la dernière archive (":"). Download the latest archive (",
    ") pour passer à":") to reach","0 % de rejet":"0% rejects","Télécharger la MAJ (.tar.gz)":"Download Update (.tar.gz)",
    "Solde Confirmé":"Confirmed Balance","Part Testnet —":"Testnet Share —","Hashrate Personnel":"Personal Hashrate",
    "Part PPLNS (500)":"PPLNS Share (500)","Est. / bloc PPLNS":"Est. / PPLNS block","Shares Acceptés":"Accepted Shares",
    "Mes Workers":"My Workers","← Retour à la Pool":"← Back to Pool","Shares OK / Rej":"Shares OK / Rej","Dernier vu":"Last seen",
    "En ligne":"Online","Hors ligne":"Offline","Paiements & Blocs Récents":"Recent Payouts & Blocks",
    "Type":"Type","Montant":"Amount","Date":"Date","En attente d'une adresse…":"Waiting for an address…",
    "Aucun worker enregistré pour cette adresse.":"No workers recorded for this address.",
    "Aucun paiement récent enregistré.":"No recent payouts recorded.",
    // Blocks & Explorer
    "Historique des blocs validés avec méthode (PPLNS / SOLO) et preuve scientifique associée":"History of validated blocks with method (PPLNS / SOLO) and associated scientific proof",
    "Rechercher":"Search","Total Blocs":"Total Blocks","Depuis #1":"Since #1","Récompense Bloc":"Block Reward",
    "Tous":"All","Clique sur un bloc pour voir sa fiche complète & sa Preuve Scientifique":"Click any block to inspect its full record & Scientific Proof",
    "Hauteur":"Height","Hash":"Hash","Méthode":"Method","← Précédent":"← Prev","Suivant →":"Next →","Précédent":"Prev",
    "Fermer ✕":"Close ✕","Exporter CSV":"Export CSV","Hash complet":"Full Hash","Bloc précédent":"Previous Block",
    "Transactions":"Transactions","Formule / Ligand":"Formula / Ligand","Score d'affinité":"Affinity Score",
    "Algorithme":"Algorithm","MolHash-V3 (68.7B) · déterministe bit-à-bit":"MolHash-V3 (68.7B) · bit-exact deterministic",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer",
    "Recherche instantanée par adresse (":"Instant lookup by address (",
    "), hash de transaction, hash de bloc ou hauteur":"), transaction hash, block hash, or height",
    "Hauteur de Chaîne":"Chain Height","Blocs confirmés":"Confirmed blocks","En attente":"Pending",
    "Derniers Blocs":"Latest Blocks","Vue complète →":"Full view →","Activité & Transactions Récentes":"Recent Activity & Transactions",
    "Adresse":"Address","Ouvrir":"Open","Aucune transaction.":"No transactions.","Fiche Adresse":"Address Record",
    "Stats Mineur →":"Miner Stats →","Fiche Transaction":"Transaction Record","Expéditeur":"Sender","Destinataire":"Recipient",
    "Frais":"Fee","Statut / Bloc":"Status / Block","Bloc introuvable.":"Block not found.","Transaction introuvable.":"Transaction not found.",
    // Science (/science)
    "Criblage déterministe MolHash-V3 · Recertification 3D AutoDock Vina 1.2.7 + filtres médicinaux RDKit (PAINS, Brenk, Lipinski, Veber)":"Deterministic MolHash-V3 screening · AutoDock Vina 1.2.7 3D recertification + RDKit medicinal filters (PAINS, Brenk, Lipinski, Veber)",
    "Export CSV":"Export CSV","Cadre Méthodologique & Transparence":"Methodological Framework & Transparency",
    "Les scores AutoDock Vina 1.2.7 et les métriques de criblage sont des":"AutoDock Vina 1.2.7 scores and screening metrics are",
    "prédictions informatiques":"computational predictions",
    "de priorisation de candidats ; ils ne prouvent pas une efficacité clinique et nécessitent des validations expérimentales en laboratoire (":"for candidate prioritization; they do not prove clinical efficacy and require experimental laboratory validation (",
    "Cibles PDB":"PDB Targets","Certifiées Vina":"Vina Certified","Analysées 3D":"3D Analyzed",
    "Blocs Scientifiques":"Scientific Blocks","Candidats on-chain":"On-chain candidates","Meilleur Score Vina":"Best Vina Score",
    "Plus négatif = plus fort":"More negative = stronger",
    "Sélectionne une molécule dans le catalogue ci-dessous pour inspecter sa structure 3D (.SDF)":"Select any molecule in the catalog below to inspect its 3D structure (.SDF)",
    "Visualiseur 3D WebGL (3Dmol.js · Protéine PDB + Ligand)":"WebGL 3D Viewer (3Dmol.js · PDB Protein + Ligand)",
    "Protéine PDB: OFF":"PDB Protein: OFF","Protéine PDB: ON":"PDB Protein: ON","Rotation":"Spin",
    "Détails & Contexte de Docking":"Docking Details & Context","Clique sur une ligne du catalogue":"Click a row in the catalog",
    "Citation BibTeX :":"BibTeX Citation:","Catalogue Moléculaire (Clique sur une ligne pour la voir en 3D)":"Molecular Catalog (Click any row to inspect in 3D)",
    "Toutes":"All","Certifiées uniquement":"Certified only","Famille & SMILES":"Family & SMILES",
    "Filtres Médicinaux":"Medicinal Filters","Exports":"Exports","Voir 3D":"View 3D",
    "10 Cibles Thérapeutiques PDB":"10 Therapeutic PDB Targets","Rotation déterministe sur chaque bloc CuraHash":"Deterministic rotation on every CuraHash block",
    "Scientific Evidence — Méthodologie, Cibles PDB & Reproductibilité":"Scientific Evidence — Methodology, PDB Targets & Reproducibility",
    "PROTOCOLE & LOGICIELS":"PROTOCOL & SOFTWARE","Pipeline déterministe vérifiable":"Verifiable Deterministic Pipeline",
    "1. Criblage déterministe":"1. Deterministic screening","MolHash-V3 (68,7 Md combinaisons)":"MolHash-V3 (68.7B combinations)",
    "lié au consensus PoUW.":"bound to PoUW consensus.","2. Conformères 3D & filtres médicinaux":"2. 3D conformers & medicinal filters",
    "3. Recertification 3D indépendante par":"3. Independent 3D recertification with",
    "sur les structures cristallographiques RCSB PDB officielles.":"against official RCSB PDB crystal structures.",
    "VALIDATION STATISTIQUE & LIMITES":"STATISTICAL VALIDATION & LIMITS","Contexte ChEMBL & contrôle négatif":"ChEMBL Context & Negative Control",
    "Les benchmarks internes contre des composés actifs ChEMBL et leurres physico-chimiques (":"Internal benchmarks against ChEMBL active compounds and physicochemical decoys (",
    ") servent uniquement à calibrer la fonction de score. Un":") are used solely to calibrate the scoring function. A",
    "ROC-AUC élevé sur un petit échantillon ciblé":"high ROC-AUC on a small targeted calibration set",
    "reflète une séparation sur ce jeu de calibration,":"reflects separation on that calibration set,",
    "pas une généralisation universelle ni une preuve clinique":"not universal generalization or clinical proof",
    ". Toute molécule candidate reste un résultat":". Every candidate molecule remains an",
    "devant être synthétisé et testé en laboratoire (":"requiring chemical synthesis and laboratory testing (",
    "Structure Cristallographique (RCSB PDB)":"Crystal Structure (RCSB PDB)","Fichier 3D Local":"Local 3D File","Source Officielle":"Official Source",
    "Ribosome 50S / cible antibactérienne":"50S Ribosome / antibacterial target",
    "Protéase NS2B-NS3 (Flavivirus / Dengue)":"NS2B-NS3 Protease (Flavivirus / Dengue)",
    "Enzyme cible antimicrobienne (RCSB 3IUT)":"Antimicrobial target enzyme (RCSB 3IUT)",
    "Cible bactérienne à haute priorité (RCSB 3QGT)":"High-priority bacterial target (RCSB 3QGT)",
    "Cible enzymatique pathogène (RCSB 3UE3)":"Pathogen enzymatic target (RCSB 3UE3)",
    "Cible structurale validée (RCSB 3UHM)":"Validated structural target (RCSB 3UHM)",
    "Cible protéique antibactérienne (RCSB 4K4O)":"Antibacterial protein target (RCSB 4K4O)",
    "(Tuberculose)":"(Tuberculosis)",
    "Cible protéique validée (RCSB 5E1L)":"Validated protein target (RCSB 5E1L)",
    "Protéase principale Mpro (SARS-CoV-2)":"Main Protease Mpro (SARS-CoV-2)",
    "Propriétés":"Properties","Filtres RDKit":"RDKit Filters","Logiciels":"Software","Données 3D":"3D Data",".PDB Protéine":".PDB Protein",
    "Meilleure affinité":"Best affinity","Candidats":"Candidates","Score Vina 1.2.7":"Vina 1.2.7 Score"
  };
  const CH_EN_TO_FR = {
    "Turning Computing Power Into Scientific Discovery.":"Transformer la Puissance de Calcul en Découverte Scientifique.",
    "CuraHash is a decentralized scientific computing network transforming distributed GPU power into verifiable molecular research.":"CuraHash est un réseau de calcul scientifique décentralisé qui transforme la puissance GPU distribuée en recherche moléculaire vérifiable.",
    "Start Mining":"Commencer à miner","Explore Scientific Results":"Explorer les Résultats Scientifiques",
    "Network Hashrate":"Hashrate Réseau","Active Miners":"Mineurs Actifs","Active Workers":"Workers Actifs",
    "Blocks Mined":"Blocs Minés","Docking Certified":"Docking Certifié","Total Rewards":"Récompenses Totales",
    "Mining Operations Dashboard":"Tableau de Bord Opérations Minage",
    "Scientific Research Explorer":"Explorateur de Recherche Scientifique",
    "In-silico computational research · Not clinically validated medicines":"Recherche informatique in silico · Ne constitue pas un médicament validé cliniquement",
    "Loading…":"Chargement…","No data":"Aucune donnée"
  };
  const CH_PH_EN = {
    "Filtrer adresse ou worker…":"Filter address or worker…",
    "Suivre mon adresse cura1… (page dédiée)":"Track my cura1… address (dedicated page)",
    "Adresse cura1..., hash TX, hash de bloc ou hauteur (ex: 120)…":"cura1... address, TX hash, block hash, or height (e.g. 120)…",
    "Filtrer PDB, famille ou SMILES…":"Filter PDB, family, or SMILES…",
    "Rechercher par hauteur (#120) ou hash…":"Search by height (#120) or hash…"
  };
  function chTranslateDynamic(txt, lang){
    if(lang === 'en'){
      return txt
        .replace(/Bloc #/g, 'Block #')
        .replace(/Dernier #/g, 'Latest #')
        .replace(/ shares acceptés/g, ' shares accepted')
        .replace(/ nœuds P2P/g, ' P2P nodes')
        .replace(/Moy\. (\d+) s \/ bloc/g, 'Avg. $1 s / block')
        .replace(/il y a (\d+ [smhj])/g, '$1 ago')
        .replace(/Rejets : /g, 'Rejected: ')
        .replace(/ en ligne \/ (\d+) worker\(s\)/g, ' online / $1 worker(s)')
        .replace(/Part Mainnet ≈ /g, 'Mainnet Share ≈ ')
        .replace(/Part Testnet au prorata/g, 'Pro-rata Testnet share')
        .replace(/\/ 20 000 blocs/g, '/ 20,000 blocks')
        .replace(/ points réels · Pic /g, ' real points · Peak ')
        .replace(/Évolution Difficulté LWMA \(/g, 'LWMA Difficulty Evolution (')
        .replace(/ blocs · Pic /g, ' blocks · Peak ')
        .replace(/\/ bloc PPLNS/g, '/ PPLNS block');
    }
    return txt;
  }
  const CH_ORIG = new WeakMap();
  const CH_LAST = new WeakMap();
  const CH_PH_ORIG = new WeakMap();
  function applyChLang(lang){
    document.documentElement.lang = lang;
    localStorage.setItem('cura_lang', lang);
    document.querySelectorAll('.ch-lang-btn').forEach(b=> b.classList.toggle('active', b.getAttribute('data-lang')===lang));
    const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    let n;
    while((n = w.nextNode())){
      if(!n.parentElement || /^(SCRIPT|STYLE|TEXTAREA|INPUT)$/.test(n.parentElement.tagName)) continue;
      const cur = n.nodeValue;
      if(!CH_ORIG.has(n) || (CH_LAST.has(n) && cur !== CH_LAST.get(n))) CH_ORIG.set(n, cur);
      const orig = CH_ORIG.get(n);
      const trimmed = orig.trim();
      let target;
      if(lang === 'fr'){
        const mapped = CH_EN_TO_FR[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : orig;
      } else {
        const mapped = CH_FR_TO_EN[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : chTranslateDynamic(orig, 'en');
      }
      if(n.nodeValue !== target) n.nodeValue = target;
      CH_LAST.set(n, target);
    }
    document.querySelectorAll('input[placeholder]').forEach(inp=>{
      if(!CH_PH_ORIG.has(inp)) CH_PH_ORIG.set(inp, inp.placeholder);
      const orig = CH_PH_ORIG.get(inp);
      inp.placeholder = lang === 'en' ? (CH_PH_EN[orig] || orig) : orig;
    });
  }
  window.__chSetLang = applyChLang;
  const initLang = localStorage.getItem('cura_lang') || 'fr';
  setTimeout(()=>applyChLang(initLang), 100);
  setInterval(()=>{
    const l = localStorage.getItem('cura_lang') || 'fr';
    if(l === 'en') applyChLang('en');
  }, 2500);

  // Zero-dependency, 100% CSP-safe interactive 3D MOL/SDF Molecular Renderer (real 3D X/Y/Z atoms + bonds)
  window.chMol3D = function(container, sdfText, opts){
    opts = opts || {};
    const lines = String(sdfText||'').split(String.fromCharCode(10));
    if(lines.length < 5) return null;
    const counts = lines[3] || '';
    const nAtoms = parseInt(counts.slice(0,3).trim(), 10) || 0;
    const nBonds = parseInt(counts.slice(3,6).trim(), 10) || 0;
    if(!nAtoms) return null;
    const rawAtoms = [], rawBonds = [], countsEl = {};
    for(let i=0;i<nAtoms;i++){
      const L = lines[4+i] || '';
      const x = parseFloat(L.slice(0,10)), y = parseFloat(L.slice(10,20)), z = parseFloat(L.slice(20,30));
      const el = (L.slice(31,34).trim() || 'C').toUpperCase();
      if(!isFinite(x)) continue;
      countsEl[el] = (countsEl[el]||0) + 1;
      rawAtoms.push({x,y,z,el});
    }
    if(!rawAtoms.length) return null;
    for(let i=0;i<nBonds;i++){
      const L = lines[4+nAtoms+i] || '';
      const a = (parseInt(L.slice(0,3).trim(),10)||0)-1;
      const b = (parseInt(L.slice(3,6).trim(),10)||0)-1;
      const ord = parseInt(L.slice(6,9).trim(),10)||1;
      if(a>=0 && b>=0 && a<rawAtoms.length && b<rawAtoms.length) rawBonds.push({a,b,ord});
    }
    // Hide hydrogens by default (standard medicinal chemistry 3D view: PyMOL/ChimeraX) so each scaffold's rings & heteroatoms stand out clearly
    const mapIdx = new Array(rawAtoms.length).fill(-1);
    const atoms = [], bonds = [];
    let cx=0, cy=0, cz=0;
    rawAtoms.forEach((a,idx)=>{
      if(a.el === 'H') return;
      mapIdx[idx] = atoms.length;
      atoms.push({x:a.x, y:a.y, z:a.z, el:a.el});
      cx+=a.x; cy+=a.y; cz+=a.z;
    });
    if(!atoms.length) return null;
    cx/=atoms.length; cy/=atoms.length; cz/=atoms.length;
    let maxR = 1;
    atoms.forEach(a=>{ a.x-=cx; a.y-=cy; a.z-=cz; const r=Math.hypot(a.x,a.y,a.z); if(r>maxR) maxR=r; });
    rawBonds.forEach(b=>{
      const na = mapIdx[b.a], nb = mapIdx[b.b];
      if(na>=0 && nb>=0) bonds.push({a:na, b:nb, ord:b.ord});
    });
    const orderEl = ['C','H','N','O','F','CL','BR','S','P'];
    const formula = orderEl.filter(e=>countsEl[e]).map(e => (e.length>1?e[0]+e.slice(1).toLowerCase():e) + (countsEl[e]>1?countsEl[e]:'')).join('');
    const hudTxt = `${formula} · ${atoms.length} atomes lourds · ${bonds.length} liaisons (H masqués)`;
    const COL = {C:'#35D9E8', N:'#3185FF', O:'#EF4444', S:'#F59E0B', F:'#32D583', CL:'#32D583', BR:'#A78BFA', P:'#F97316', H:'#94A3B8'};
    const RAD = {C:0.42, N:0.40, O:0.39, S:0.48, F:0.36, CL:0.46, H:0.24};
    container.innerHTML = '';
    const cv = document.createElement('canvas');
    cv.style.cssText = 'width:100%;height:100%;display:block;cursor:grab';
    container.appendChild(cv);
    const ctx = cv.getContext('2d');
    let rx = 0.35, ry = 0.4, zoom = 1.0, spin = opts.spin !== false, style = opts.style || 'stick';
    let drag = false, lx = 0, ly = 0, raf = 0;

    cv.onpointerdown = e => { drag = true; lx = e.clientX; ly = e.clientY; cv.style.cursor='grabbing'; cv.setPointerCapture(e.pointerId); };
    cv.onpointerup = () => { drag = false; cv.style.cursor='grab'; };
    cv.onpointermove = e => { if(!drag) return; ry += (e.clientX-lx)*0.01; rx += (e.clientY-ly)*0.01; lx=e.clientX; ly=e.clientY; };
    cv.onwheel = e => { e.preventDefault(); zoom = Math.max(0.55, Math.min(2.2, zoom * (e.deltaY>0 ? 0.92 : 1.08))); };

    function frame(){
      const dpr = window.devicePixelRatio || 1;
      const w = container.clientWidth || 420, h = container.clientHeight || 340;
      if(cv.width !== Math.round(w*dpr) || cv.height !== Math.round(h*dpr)){ cv.width = Math.round(w*dpr); cv.height = Math.round(h*dpr); }
      ctx.setTransform(dpr,0,0,dpr,0,0);
      const bg = ctx.createRadialGradient(w*0.5,h*0.45,10,w*0.5,h*0.5,Math.max(w,h)*0.65);
      bg.addColorStop(0,'#122238'); bg.addColorStop(1,'#080D18');
      ctx.fillStyle = bg; ctx.fillRect(0,0,w,h);

      if(spin && !drag) ry += 0.008;
      const sx = Math.sin(rx), cxr = Math.cos(rx), sy = Math.sin(ry), cyr = Math.cos(ry);
      const scale = (Math.min(w,h) * 0.37 / maxR) * zoom;
      const proj = atoms.map(a=>{
        const x1 = a.x*cyr + a.z*sy, z1 = -a.x*sy + a.z*cyr;
        const y2 = a.y*cxr - z1*sx, z2 = a.y*sx + z1*cxr;
        const p = 1 / (1 - z2/(maxR*4.5));
        return {x: w/2 + x1*scale*p, y: h/2 - y2*scale*p, z: z2, p, el: a.el};
      });

      const items = [];
      bonds.forEach(b=> items.push({t:'b', z:(proj[b.a].z+proj[b.b].z)/2, b}));
      proj.forEach((p,i)=> items.push({t:'a', z:p.z, p, i}));
      items.sort((u,v)=> u.z - v.z);

      items.forEach(it=>{
        if(it.t==='b'){
          const p1 = proj[it.b.a], p2 = proj[it.b.b];
          const dx = p2.x-p1.x, dy = p2.y-p1.y, len = Math.hypot(dx,dy)||1;
          const nx = -dy/len*2.3, ny = dx/len*2.3;
          ctx.strokeStyle = style==='surface' ? 'rgba(139,155,178,0.45)' : 'rgba(148,163,184,0.72)';
          ctx.lineWidth = Math.max(1.5, 2.8 * ((p1.p+p2.p)/2));
          ctx.lineCap = 'round';
          if(it.b.ord === 2){
            ctx.beginPath(); ctx.moveTo(p1.x+nx,p1.y+ny); ctx.lineTo(p2.x+nx,p2.y+ny); ctx.stroke();
            ctx.beginPath(); ctx.moveTo(p1.x-nx,p1.y-ny); ctx.lineTo(p2.x-nx,p2.y-ny); ctx.stroke();
          } else {
            ctx.beginPath(); ctx.moveTo(p1.x,p1.y); ctx.lineTo(p2.x,p2.y); ctx.stroke();
          }
        } else {
          const p = it.p, col = COL[p.el] || '#35D9E8';
          const baseR = (RAD[p.el] || 0.4) * scale * p.p * (style==='surface' ? 1.85 : 0.72);
          if(style==='surface'){
            ctx.fillStyle = col + '26';
            ctx.beginPath(); ctx.arc(p.x, p.y, baseR, 0, Math.PI*2); ctx.fill();
            ctx.strokeStyle = col + '55'; ctx.lineWidth = 1; ctx.stroke();
          } else {
            const g = ctx.createRadialGradient(p.x-baseR*0.32, p.y-baseR*0.32, baseR*0.1, p.x, p.y, baseR);
            g.addColorStop(0, '#FFFFFF'); g.addColorStop(0.28, col); g.addColorStop(1, '#081222');
            ctx.fillStyle = g;
            ctx.beginPath(); ctx.arc(p.x, p.y, Math.max(3, baseR), 0, Math.PI*2); ctx.fill();
            if(p.el !== 'C' && baseR > 5.5){
              ctx.fillStyle = '#FFFFFF';
              ctx.font = '700 ' + Math.round(Math.min(11, baseR*1.1)) + 'px monospace';
              ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
              ctx.fillText(p.el, p.x, p.y + 0.5);
            }
          }
        }
      });
      ctx.fillStyle = 'rgba(139,155,178,0.85)';
      ctx.font = '11px monospace';
      ctx.textAlign = 'left'; ctx.textBaseline = 'top';
      ctx.fillText(hudTxt, 12, 10);
      raf = requestAnimationFrame(frame);
    }
    frame();
    return {
      setStyle: s => { style = s; },
      toggleSpin: () => { spin = !spin; },
      reset: () => { rx = 0.35; ry = 0.4; zoom = 1.0; },
      destroy: () => cancelAnimationFrame(raf)
    };
  };
})();
</script>
<script>
let heroViewer = null, heroLoaded = false;

function initHero3D(mol){
  if(heroLoaded || !mol) return;
  const sdfUrl = mol.sdf_url || (mol.sdf_file ? '/api/certified/' + encodeURIComponent(mol.sdf_file) : '');
  const pdb = (mol.pdb_id || mol.pdb || '').toUpperCase();
  if(!sdfUrl) return;
  const el = document.getElementById('hero3d');
  document.getElementById('heroMolLabel').textContent = (pdb || mol.target_id || 'PDB') + ' · ' + (mol.scaffold || 'Ligand 3D');
  document.getElementById('heroMolScore').textContent = mol.vina_kcal != null ? Number(mol.vina_kcal).toFixed(2) + ' kcal/mol' : 'Vina 3D';
  heroLoaded = true;

  fetch(sdfUrl).then(r=>r.text()).then(sdf=>{
    const try3dmol = () => {
      if(typeof $3Dmol !== 'undefined'){
        el.innerHTML = '';
        heroViewer = $3Dmol.createViewer(el, {backgroundColor: '#0A1220'});
        const lm = heroViewer.addModel(sdf, 'sdf');
        lm.setStyle({elem:'H'}, {});
        lm.setStyle({not:{elem:'H'}}, {stick: {radius: 0.17, colorscheme: 'cyanCarbon'}, sphere: {scale: 0.32, colorscheme: 'cyanCarbon'}});
        heroViewer.zoomTo();
        heroViewer.zoom(1.12);
        heroViewer.render();
        heroViewer.spin('y', 0.45);
      } else {
        heroViewer = window.chMol3D(el, sdf, {spin: true, style: 'stick'});
      }
    };
    if(typeof $3Dmol === 'undefined') setTimeout(try3dmol, 350); else try3dmol();
  }).catch(()=>{});
}

async function loadHome(){
  try {
    const [info, net, blks, cert] = await Promise.all([
      fetch('/api/info').then(r=>r.json()),
      fetch('/api/network/stats').then(r=>r.json()).catch(()=>({})),
      fetch('/api/blocks').then(r=>r.json()),
      fetch('/api/certified').then(r=>r.json()).catch(()=>({molecules:[]})),
    ]);
    const hr = Number(net.total_hashrate_lps || info.network_hashrate_lps || 0);
    document.getElementById('kHash').textContent = hr > 0 ? chFmtHash(hr) : 'N/A';
    document.getElementById('kNodes').textContent = (net.total_nodes || 1) + ' nœuds actifs';
    document.getElementById('kMiners').textContent = Number(net.total_miners ?? info.active_miners ?? 0);
    document.getElementById('kWorkers').textContent = Number(net.total_workers ?? info.active_workers ?? 0);
    document.getElementById('kHeight').textContent = '#' + Number(info.height || 0).toLocaleString();
    document.getElementById('kDiff').textContent = 'Diff ' + Number(info.difficulty || 0).toLocaleString();
    const mols = cert.molecules || [];
    const nCert = Number(cert.lab_certified ?? mols.filter(m=>m.lab_certified).length);
    document.getElementById('kCert').textContent = nCert + ' / ' + Number(cert.count ?? mols.length);
    document.getElementById('kSupply').textContent = Number(info.supply_cura ?? (Number(info.height||0)*10)).toLocaleString() + ' CURA';

    document.getElementById('homeBlocks').innerHTML = (blks.blocks||[]).slice(0,8).map(b=>{
      const isP = Number(b.payouts||1) > 1;
      return `<tr class="clickable" onclick="location.href='/blocks?h=${b.height}'">
        <td class="mono"><strong>#${b.height}</strong></td>
        <td>${isP?'<span class="ch-badge ch-badge-cyan">PPLNS</span>':'<span class="ch-badge ch-badge-amber">SOLO</span>'}</td>
        <td class="mono">${b.target_id||'—'}</td>
        <td class="mono c-purple">${b.affinity_kcal!=null?Number(b.affinity_kcal).toFixed(2)+' kcal/mol':'—'}</td>
        <td class="muted">${chAgo(b.timestamp)}</td>
      </tr>`;
    }).join('') || '<tr><td colspan="5" class="muted">No data</td></tr>';

    const topMol = mols.find(m=>m.lab_certified && (m.sdf_url||m.sdf_file)) || mols.find(m=>m.sdf_url||m.sdf_file);
    if(topMol) initHero3D(topMol);

    document.getElementById('homeMols').innerHTML = mols.slice(0,8).map(m=>`
      <tr class="clickable" onclick="location.href='/science'">
        <td class="mono"><strong>${m.pdb_id||m.pdb||m.target_id||'—'}</strong></td>
        <td class="mono c-cyan">${m.vina_kcal!=null?Number(m.vina_kcal).toFixed(2)+' kcal/mol':'—'}</td>
        <td>${m.scaffold||m.family||'Ligand'}</td>
        <td>${m.lab_certified?'<span class="ch-badge ch-badge-green">Certifiée</span>':'<span class="ch-badge">Analysée</span>'}</td>
      </tr>`).join('') || '<tr><td colspan="4" class="muted">No data</td></tr>';
  } catch(e){ console.error(e); }
}
loadHome();
setInterval(loadHome, 15000);
</script>
</body>
</html>"###;

const POOL_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Mining Operations Dashboard (PPLNS &amp; SOLO) — CuraHash</title>
<link rel="stylesheet" href="/theme.css">
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-brand-tag">Testnet</span>
    </a>
    <div class="ch-links" id="chNavLinks"><a href="/" class="">Accueil</a><a href="/pool" class="active">Minage</a><a href="/blocks" class="">Blocs</a><a href="/explorer" class="">Explorateur</a><a href="/science" class="">Science</a><a href="/research-observatory" class="">Observatory</a><a href="/wallet" class="">Wallet</a><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Docs</a><a href="#contact" onclick="openChContact(event)">Contact</a></div>
    <div class="ch-nav-right">
      <div class="ch-net-pill" id="chNetPill"><span class="ch-dot"></span><span class="mono" id="chNavHeight">Testnet Live</span></div>
      <div class="ch-lang">
        <button class="ch-lang-btn active" data-lang="fr" onclick="window.__chSetLang&&window.__chSetLang('fr')">FR</button>
        <button class="ch-lang-btn" data-lang="en" onclick="window.__chSetLang&&window.__chSetLang('en')">EN</button>
      </div>
      <a class="ch-btn ch-btn-primary ch-nav-cta" href="/pool">Start Mining</a>
      <button class="ch-nav-burger" aria-label="Menu" onclick="document.getElementById('chNavLinks').classList.toggle('open')">&#9776;</button>
    </div>
  </nav>
</header>
<div id="ch-node-update-banner" style="background:linear-gradient(90deg,rgba(245,158,11,.18),rgba(239,68,68,.16),rgba(245,158,11,.18));border-bottom:1px solid rgba(245,158,11,.45);color:#fef3c7;padding:10px 16px;font-size:13px;line-height:1.45;text-align:center;">
  <div style="max-width:1200px;margin:0 auto;display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:8px 14px;">
    <span style="background:#f59e0b;color:#0b1120;font-weight:800;padding:2px 8px;border-radius:999px;font-size:11px;letter-spacing:.04em;">NODE OPERATORS / OPÉRATEURS DE NŒUDS</span>
    <span><strong>Rotation des maladies active (#2120+ · Cancer → Alzheimer → Parkinson → AMR) :</strong> mettez à jour votre nœud (<code style="background:rgba(15,23,42,.7);padding:2px 6px;border-radius:4px;color:#fde68a;">git pull &amp;&amp; cargo build --release --bin cura-node</code>) · <em>Node operators: please rebuild cura-node to stay synced.</em> <span style="color:#86efac;font-weight:600;">Miners v1.1.0: NO update needed / Mineurs : aucune MAJ requise.</span></span>
  </div>
</div>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <h1>Mining Operations Dashboard</h1>
      <p>Nœud complet &amp; pool intégrée · PPLNS (frais 2 % Pot de Listing) &amp; SOLO simultané · Sans serveur central</p>
    </div>
    <div class="ch-search-row" style="min-width:320px;max-width:440px;width:100%">
      <input class="ch-input mono" id="addrGo" placeholder="Suivre mon adresse cura1… (page dédiée)" onkeydown="if(event.key==='Enter')openMiner()">
      <button class="ch-btn ch-btn-primary" onclick="openMiner()">Mes Stats</button>
    </div>
  </div>

  <!-- Compact 8-tile Global KPI Grid (including PPLNS & SOLO blocks) -->
  <div class="ch-kpi-grid">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hashrate Réseau</div><div class="ch-kpi-val c-cyan" id="pNetHash">—</div><div class="ch-kpi-sub" id="pNetNodes">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hashrate Pool</div><div class="ch-kpi-val c-blue" id="pPoolHash">—</div><div class="ch-kpi-sub" id="pShares">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Mineurs / Workers</div><div class="ch-kpi-val" id="pWorkers">—</div><div class="ch-kpi-sub">Connectés en direct</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Difficulté Réseau</div><div class="ch-kpi-val" id="pDiff">—</div><div class="ch-kpi-sub" id="pHeight">Bloc #—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs PPLNS</div><div class="ch-kpi-val c-cyan" id="pBlkPplns">—</div><div class="ch-kpi-sub" id="pBlkPplnsSub">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs SOLO</div><div class="ch-kpi-val c-amber" id="pBlkSolo">—</div><div class="ch-kpi-sub" id="pBlkSoloSub">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Récompense / Temps</div><div class="ch-kpi-val c-green" id="pRew">10,00 CURA</div><div class="ch-kpi-sub" id="pAvgTime">Cible ~60 s</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Pot de Listing (2 %)</div><div class="ch-kpi-val c-purple" id="pTreas">—</div><div class="ch-kpi-sub mono">cura1k4v5…kmg3</div></div>
  </div>

  <!-- Compact Testnet Progress Banner -->
  <div class="ch-card" style="margin-top:14px;padding:14px 18px">
    <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;margin-bottom:8px">
      <div><strong>Fin du Testnet &amp; Mainnet :</strong> <span class="muted small">20 000 blocs ou 27 janvier 2027 · 1 % Mainnet (210 000 CURA) distribués au prorata · Snapshot annoncé 72 h avant</span></div>
      <div class="mono small c-cyan" id="pTnPct">—</div>
    </div>
    <div class="ch-progress"><div class="ch-progress-bar" id="pTnBar" style="width:1%"></div></div>
  </div>

  <!-- Dual Analytical Charts: Hashrate Evolution + Block Production -->
  <div class="ch-grid-2" style="margin-top:16px">
    <section class="ch-card">
      <div class="ch-card-head">
        <div>
          <h2 class="ch-card-title">Évolution du Hashrate</h2>
          <span class="small muted" id="chartSub">Données réelles</span>
        </div>
        <div class="ch-tabs" id="tfTabs">
          <button class="ch-tab active" onclick="setTf('1h',this)">1H</button>
          <button class="ch-tab" onclick="setTf('24h',this)">24H</button>
          <button class="ch-tab" onclick="setTf('7d',this)">7J</button>
          <button class="ch-tab" onclick="setTf('diff',this)">Difficulté</button>
        </div>
      </div>
      <div class="ch-chart-wrap" id="poolChart"></div>
    </section>

    <section class="ch-card">
      <div class="ch-card-head">
        <div>
          <h2 class="ch-card-title">Production de Blocs (PPLNS vs SOLO)</h2>
          <span class="small muted">25 derniers blocs · Intervalles &amp; mode</span>
        </div>
        <div style="display:flex;gap:8px">
          <span class="ch-badge ch-badge-cyan">PPLNS</span>
          <span class="ch-badge ch-badge-amber">SOLO</span>
        </div>
      </div>
      <div class="ch-chart-wrap" id="blkChart"></div>
    </section>
  </div>

  <!-- PPLNS & SOLO Connection Setup -->
  <div class="ch-grid-2" style="margin-top:16px">
    <div class="ch-card">
      <div class="ch-card-head">
        <h3 class="ch-card-title">Minage PPLNS (Recommandé)</h3>
        <span class="ch-badge ch-badge-cyan">Fenêtre 500 shares · Frais 2 %</span>
      </div>
      <p class="small muted" style="margin:0 0 8px">Paiements proportionnels directs dans la coinbase de chaque bloc PPLNS trouvé.</p>
      <div class="ch-code-box" id="cmdPplns">./cura-miner --node https://curahash.be --address VOTRE_ADRESSE_CURA1 --worker rig01<button class="ch-btn ch-btn-sm ch-copy-btn" onclick="chCopy(this.parentNode.childNodes[0].textContent,this)">Copier</button></div>
    </div>
    <div class="ch-card">
      <div class="ch-card-head">
        <h3 class="ch-card-title">Minage SOLO Direct</h3>
        <span class="ch-badge ch-badge-amber">100 % du bloc · 0 % frais</span>
      </div>
      <div style="margin:0 0 10px;padding:8px 10px;border-radius:8px;border:1px solid rgba(245,158,11,.35);background:rgba(245,158,11,.08);font-size:12px;color:#FDE68A;display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap">
        <span><strong>Info Réseau :</strong> le minage <strong>SOLO</strong> est actif directement <strong>en local sur votre propre PC</strong> (via votre propre <span class="mono">cura-node</span> connecté en P2P) afin de renforcer et décentraliser le réseau CuraHash.</span>
        <a class="ch-btn ch-btn-teal ch-btn-sm" href="https://github.com/Curahash/curahash/releases" target="_blank" rel="noopener">Télécharger cura-node (GitHub) ↗</a>
      </div>
      <p class="small muted" style="margin:0 0 8px">Minez en SOLO directement sur votre nœud local (<span class="mono">./cura-node --peers 94.104.195.130:8350</span>) :</p>
      <div class="ch-code-box" id="cmdSolo">./cura-miner --node http://127.0.0.1:8352 --address VOTRE_ADRESSE_CURA1 --worker solo01 --solo<button class="ch-btn ch-btn-sm ch-copy-btn" onclick="chCopy(this.parentNode.childNodes[0].textContent,this)">Copier</button></div>
    </div>
  </div>

  <!-- Downloads Bar -->
  <div class="ch-card" style="margin-top:14px;padding:14px 18px;display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap">
    <div class="small"><strong style="color:var(--text)">Binaires officiels (Linux x86_64 CUDA/OpenCL/CPU) :</strong> <span class="muted">Pool URL <span class="mono">https://curahash.be</span> · Port P2P <span class="mono">8350</span></span></div>
    <div style="display:flex;gap:8px;flex-wrap:wrap">
      <a class="ch-btn ch-btn-teal ch-btn-sm" href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger cura-miner (.tar.gz)</a>
      <a class="ch-btn ch-btn-sm" href="https://github.com/Curahash/curahash/releases" target="_blank" rel="noopener">GitHub Releases</a>
    </div>
  </div>

  <!-- Active Workers Table -->
  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head">
      <h2 class="ch-card-title">Workers Connectés <span class="ch-badge ch-badge-green" id="wBadge">0</span></h2>
      <div class="ch-search-row" style="min-width:240px">
        <input class="ch-input" id="wFilter" placeholder="Filtrer adresse ou worker…" oninput="renderWorkers()">
      </div>
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead>
          <tr>
            <th class="sortable" onclick="sortW('worker')">Worker ↕</th>
            <th class="sortable" onclick="sortW('address')">Adresse ↕</th>
            <th>Mode</th>
            <th class="sortable" onclick="sortW('hashrate')">Hashrate ↕</th>
            <th>Diff Share</th>
            <th class="sortable" onclick="sortW('shares')">Shares / Blocs SOLO ↕</th>
            <th>Dernière activité</th>
          </tr>
        </thead>
        <tbody id="wBody"><tr><td colspan="7" class="muted">Loading…</td></tr></tbody>
      </table>
    </div>
  </section>

  <!-- Recent Block Rewards -->
  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head">
      <h2 class="ch-card-title">Historique des Blocs &amp; Récompenses</h2>
      <a class="small" href="/blocks">Tous les blocs →</a>
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead><tr><th>Bloc</th><th>Mode</th><th>Mineur / Pool</th><th>Récompense</th><th>Cible PDB</th><th>Affinité</th><th>Âge</th></tr></thead>
        <tbody id="rBody"><tr><td colspan="7" class="muted">Loading…</td></tr></tbody>
      </table>
    </div>
  </section>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <div class="ch-brand" style="margin-bottom:10px"><img src="/logo.svg" alt="CuraHash"><span>CuraHash</span></div>
      <p class="small muted" style="margin:0;max-width:340px">
        CuraHash — Decentralized Computing for Scientific Discovery. Proof-of-Useful-Work blockchain transforming distributed GPU power into deterministic, verifiable molecular docking research.
      </p>
    </div>
    <div>
      <h4>Infrastructure</h4>
      <ul>
        <li><a href="/pool">Mining Pool (PPLNS &amp; SOLO)</a></li>
        <li><a href="/blocks">Blocs Minés</a></li>
        <li><a href="/explorer">Explorateur Blockchain</a></li>
        <li><a href="/wallet">Web Wallet Non-Custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Scientific Research Explorer</a></li>
        <li><a href="/api/certified.sdf">Export Multi-SDF 3D</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR JSON</a></li>
        <li><a href="/api/info">API Publique (/api/info)</a></li>
      </ul>
    </div>
    <div>
      <h4>Communauté &amp; Contact</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub &amp; Documentation</a></li>
        <li><a href="https://github.com/Curahash/curahash/releases" target="_blank" rel="noopener">Téléchargements Binaires</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord Officiel</a></li>
        <li><a href="#contact" onclick="openChContact(event)">Contact &amp; Support</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Open-Source Protocol · MolHash-V3 + AutoDock Vina 1.2.7 + RDKit</span>
    <span class="mono">In-silico computational research · Not clinically validated medicines</span>
  </div>
</footer>
<div id="chContactModal" style="display:none;position:fixed;inset:0;z-index:9999;background:rgba(2,6,23,.78);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;" onclick="if(event.target===this)closeChContact()">
  <div style="background:#0f172a;border:1px solid rgba(56,189,248,.35);border-radius:16px;max-width:480px;width:100%;padding:24px;color:#e2e8f0;box-shadow:0 24px 60px rgba(0,0,0,.6);">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:19px;color:#f8fafc;">Contact CuraHash</h3>
      <button type="button" onclick="closeChContact()" style="background:none;border:none;color:#94a3b8;font-size:22px;cursor:pointer;line-height:1;">&times;</button>
    </div>
    <p style="margin:0 0 14px;font-size:13px;color:#94a3b8;">Laboratoire, chercheur, mineur, opérateur de nœud ou partenaire ? Votre message arrive directement dans notre boîte privée CuraHash.</p>
    <form id="chContactForm" onsubmit="submitChContact(event)" style="display:flex;flex-direction:column;gap:10px;">
      <input type="text" id="chCName" required maxlength="100" placeholder="Votre nom / Name" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="email" id="chCEmail" required maxlength="150" placeholder="Votre email / Your email" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="text" id="chCOrg" maxlength="120" placeholder="Laboratoire / Organisation (optionnel)" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <select id="chCSubject" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
        <option value="Lab / Academic Collaboration">Laboratoire / Recherche scientifique</option>
        <option value="Mining / Node Support">Minage / Opérateur de nœud</option>
        <option value="Exchange / Partnership">Exchange / Partenariat</option>
        <option value="Bug / Security">Bug / Sécurité</option>
        <option value="Other">Autre / Other</option>
      </select>
      <input type="text" id="chCHp" autocomplete="off" tabindex="-1" style="display:none;" aria-hidden="true">
      <textarea id="chCMsg" required rows="4" maxlength="3000" placeholder="Votre message..." style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;resize:vertical;"></textarea>
      <div id="chCStatus" style="font-size:13px;min-height:18px;"></div>
      <button type="submit" id="chCBtn" style="background:linear-gradient(90deg,#06b6d4,#10b981);color:#04111d;font-weight:700;border:none;border-radius:10px;padding:11px 16px;font-size:14px;cursor:pointer;">Envoyer / Send Message</button>
    </form>
  </div>
</div>
<script>
function openChContact(e){if(e)e.preventDefault();var m=document.getElementById('chContactModal');if(m)m.style.display='flex';}
function closeChContact(){var m=document.getElementById('chContactModal');if(m)m.style.display='none';}
async function submitChContact(e){
  e.preventDefault();
  var btn=document.getElementById('chCBtn'), st=document.getElementById('chCStatus');
  btn.disabled=true; st.style.color='#38bdf8'; st.textContent='Envoi en cours...';
  try{
    var r=await fetch('/api/contact',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({
      name:document.getElementById('chCName').value.trim(),
      email:document.getElementById('chCEmail').value.trim(),
      organization:(document.getElementById('chCOrg')?document.getElementById('chCOrg').value.trim():''),
      subject:document.getElementById('chCSubject').value,
      message:document.getElementById('chCMsg').value.trim(),
      website:document.getElementById('chCHp').value
    })});
    var d=await r.json();
    if(r.ok && d.ok){
      st.style.color='#34d399'; st.textContent='Message envoyé avec succès ! Nous vous répondrons rapidement.';
      document.getElementById('chContactForm').reset();
      setTimeout(closeChContact, 1800);
    }else{
      st.style.color='#f87171'; st.textContent=d.error||'Erreur lors de l envoi.';
    }
  }catch(_){st.style.color='#f87171'; st.textContent='Erreur réseau, réessayez.';}
  btn.disabled=false;
}
</script>
<script src="/i18n.js"></script>
<script>
(function(){
  window.chFmtHash = function(h){
    h = Number(h||0);
    if(!isFinite(h) || h<=0) return '0 mol/s';
    if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
    if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
    if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
    return Math.round(h)+' mol/s';
  };
  window.chShort = function(s, a, b){
    if(!s) return '—'; s = String(s);
    a = a||10; b = b||6;
    return s.length <= a+b+3 ? s : s.slice(0,a)+'…'+s.slice(-b);
  };
  window.chAgo = function(ts){
    if(!ts) return '—';
    const d = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
    if(d < 60) return d+'s';
    if(d < 3600) return Math.floor(d/60)+'m '+ (d%60)+'s';
    if(d < 86400) return Math.floor(d/3600)+'h';
    return Math.floor(d/86400)+'j';
  };
  window.chCopy = function(txt, btn){
    navigator.clipboard.writeText(txt).then(function(){
      if(!btn) return;
      const old = btn.textContent; btn.textContent = 'Copié ✓';
      setTimeout(function(){ btn.textContent = old; }, 1400);
    });
  };
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el = document.getElementById('chNavHeight');
    if(el && d && d.height != null) el.textContent = 'Testnet #' + Number(d.height).toLocaleString();
  }).catch(()=>{});

  // 100% Complete Bidirectional FR <-> EN Switcher (instant, zero-freeze, covers static + dynamic + placeholders)
  const CH_FR_TO_EN = {
    // Nav & Footer
    "Accueil":"Home","Minage":"Mining","Blocs":"Blocks","Explorateur":"Explorer","Science":"Science","Wallet":"Wallet",
    "Commencer à miner":"Start Mining","Explorer les Résultats Scientifiques":"Explore Scientific Results",
    "Blocs Minés":"Mined Blocks","Explorateur Blockchain":"Blockchain Explorer","Web Wallet Non-Custodial":"Non-Custodial Web Wallet",
    "Science & Données":"Science & Data","Export Multi-SDF 3D":"Multi-SDF 3D Export","Bundle FAIR JSON":"FAIR JSON Bundle",
    "API Publique (/api/info)":"Public API (/api/info)","Communauté & Contact":"Community & Contact",
    "Discord Officiel":"Official Discord","GitHub & Documentation":"GitHub & Documentation",
    "Téléchargements Binaires":"Binary Downloads","Contact & Support":"Contact & Support",
    // Home (/)
    "Comment fonctionne le Proof-of-Useful-Work CuraHash":"How CuraHash Proof-of-Useful-Work Works",
    "Puissance de calcul distribuée":"Distributed Computing Power",
    "Les mineurs GPU et CPU rejoignent le réseau en mode SOLO ou PPLNS directement sur n'importe quel nœud complet, sans infrastructure centralisée.":"GPU and CPU miners join the network in SOLO or PPLNS mode directly on any full node, without centralized pool infrastructure.",
    "Docking moléculaire déterministe":"Deterministic Molecular Docking",
    "Chaque hash évalue des ligands contre 10 cibles biologiques PDB réelles (MolHash-V3), puis les meilleurs candidats sont recertifiés en 3D par AutoDock Vina 1.2.7 et RDKit.":"Every hash evaluates ligands against 10 real RCSB PDB biological targets (MolHash-V3), then top candidates are independently recertified in 3D by AutoDock Vina 1.2.7 and RDKit.",
    "Résultats ouverts et vérifiables":"Open & Verifiable Results",
    "Les molécules candidates, scores d'affinité, filtres médicinaux (PAINS, Brenk, Lipinski) et structures 3D (.SDF / FAIR JSON) sont publiés librement pour la recherche.":"Candidate molecules, binding affinity scores, medicinal chemistry filters (PAINS, Brenk, Lipinski) and 3D structures (.SDF / FAIR JSON) are openly published for research.",
    "Derniers Blocs Validés":"Latest Validated Blocks","Tous les blocs →":"All blocks →",
    "Candidats Moléculaires 3D (Vina 1.2.7)":"3D Molecular Candidates (Vina 1.2.7)","Ouvrir en 3D →":"Open in 3D →",
    "Explorateur 3D →":"3D Explorer →","10 CURA / bloc":"10 CURA / block","Rigs GPU / CPU":"GPU / CPU Rigs",
    "Chargement de la structure 3D certifiée…":"Loading certified 3D structure…",
    "Mineur / Pool":"Miner / Pool","Cible":"Target","Affinité":"Affinity","Âge":"Age","Cible PDB":"PDB Target",
    "Famille":"Family","Score Vina":"Vina Score","Statut":"Status","Certifiée":"Certified","Analysée":"Analyzed",
    // Pool (/pool)
    "Nœud complet & pool intégrée · PPLNS (frais 2 % Pot de Listing) & SOLO simultané · Sans serveur central":"Full node & built-in pool · Simultaneous PPLNS (2% Listing Treasury fee) & SOLO · Zero central server",
    "Mes Stats":"My Stats","Hashrate Réseau":"Network Hashrate","Hashrate Pool":"Pool Hashrate",
    "Mineurs / Workers":"Miners / Workers","Connectés en direct":"Connected live","Difficulté Réseau":"Network Difficulty",
    "Blocs PPLNS":"PPLNS Blocks","Blocs SOLO":"SOLO Blocks","Récompense / Temps":"Reward / Block Time",
    "Cible ~60 s":"Target ~60 s","Pot de Listing (2 %)":"Listing Treasury (2%)",
    "Fin du Testnet & Mainnet :":"Testnet End & Mainnet:",
    "20 000 blocs ou 27 janvier 2027 · 1 % Mainnet (210 000 CURA) distribués au prorata · Snapshot annoncé 72 h avant":"20,000 blocks or January 27, 2027 · 1% Mainnet (210,000 CURA) distributed pro-rata · Snapshot announced 72h in advance",
    "Évolution du Hashrate":"Hashrate Evolution","Données réelles":"Real live data","Difficulté":"Difficulty","7J":"7D",
    "Production de Blocs (PPLNS vs SOLO)":"Block Production (PPLNS vs SOLO)","25 derniers blocs · Intervalles & mode":"Last 25 blocks · Intervals & mode",
    "Minage PPLNS (Recommandé)":"PPLNS Mining (Recommended)","Fenêtre 500 shares · Frais 2 %":"500-share window · 2% fee",
    "Paiements proportionnels directs dans la coinbase de chaque bloc PPLNS trouvé.":"Direct proportional payouts in the coinbase of every PPLNS block found.",
    "Minage SOLO Direct":"Direct SOLO Mining","100 % du bloc · 0 % frais":"100% of block · 0% fee",
    "Info Réseau :":"Network Notice:",
    "le minage":"SOLO mining","va prochainement passer":"will soon transition to","en local sur votre propre PC":"local mode on your own PC",
    "(via votre propre":"(via your own","connecté en P2P) afin de renforcer et décentraliser le réseau CuraHash.":"connected over P2P) to strengthen and decentralize the CuraHash network.",
    "Minez en SOLO directement sur votre nœud local (":"Mine SOLO directly on your local node (",
    "Binaires officiels (Linux x86_64 CUDA/OpenCL/CPU) :":"Official binaries (Linux x86_64 CUDA/OpenCL/CPU):",
    "· Port P2P":"· P2P Port","Télécharger cura-miner (.tar.gz)":"Download cura-miner (.tar.gz)","Télécharger cura-node (GitHub) ↗":"Download cura-node (GitHub) ↗",
    "Workers Connectés":"Connected Workers","Worker ↕":"Worker ↕","Adresse ↕":"Address ↕","Mode":"Mode",
    "Hashrate ↕":"Hashrate ↕","Diff Share":"Share Diff","Shares OK / Rej ↕":"Shares OK / Rej ↕","Dernière activité":"Last seen",
    "Réseau (SOLO)":"Network (SOLO)","À jour":"Up to date","⚠ MAJ requise":"⚠ Update needed",
    "Historique des Blocs & Récompenses":"Block & Reward History","Bloc":"Block","Mineur":"Miner","Récompense":"Reward",
    "Copier":"Copy","Aucun worker actif.":"No active workers.","Collecte des mesures réelles en cours…":"Collecting live measurements…",
    "Collecte de la difficulté…":"Collecting difficulty data…",
    // Miner (/miner)
    "Statistiques Mineur":"Miner Statistics","Saisis ton adresse cura1… ci-dessous":"Enter your cura1… address below",
    "Afficher":"Show","⚠ Mise à jour du mineur recommandée":"⚠ Miner update recommended",
    "Un de vos workers a un taux de shares rejetés élevé (ancienne version de":"One of your workers has a high rejected share rate (outdated version of",
    "). Téléchargez la dernière archive (":"). Download the latest archive (",
    ") pour passer à":") to reach","0 % de rejet":"0% rejects","Télécharger la MAJ (.tar.gz)":"Download Update (.tar.gz)",
    "Solde Confirmé":"Confirmed Balance","Part Testnet —":"Testnet Share —","Hashrate Personnel":"Personal Hashrate",
    "Part PPLNS (500)":"PPLNS Share (500)","Est. / bloc PPLNS":"Est. / PPLNS block","Shares Acceptés":"Accepted Shares",
    "Mes Workers":"My Workers","← Retour à la Pool":"← Back to Pool","Shares OK / Rej":"Shares OK / Rej","Dernier vu":"Last seen",
    "En ligne":"Online","Hors ligne":"Offline","Paiements & Blocs Récents":"Recent Payouts & Blocks",
    "Type":"Type","Montant":"Amount","Date":"Date","En attente d'une adresse…":"Waiting for an address…",
    "Aucun worker enregistré pour cette adresse.":"No workers recorded for this address.",
    "Aucun paiement récent enregistré.":"No recent payouts recorded.",
    // Blocks & Explorer
    "Historique des blocs validés avec méthode (PPLNS / SOLO) et preuve scientifique associée":"History of validated blocks with method (PPLNS / SOLO) and associated scientific proof",
    "Rechercher":"Search","Total Blocs":"Total Blocks","Depuis #1":"Since #1","Récompense Bloc":"Block Reward",
    "Tous":"All","Clique sur un bloc pour voir sa fiche complète & sa Preuve Scientifique":"Click any block to inspect its full record & Scientific Proof",
    "Hauteur":"Height","Hash":"Hash","Méthode":"Method","← Précédent":"← Prev","Suivant →":"Next →","Précédent":"Prev",
    "Fermer ✕":"Close ✕","Exporter CSV":"Export CSV","Hash complet":"Full Hash","Bloc précédent":"Previous Block",
    "Transactions":"Transactions","Formule / Ligand":"Formula / Ligand","Score d'affinité":"Affinity Score",
    "Algorithme":"Algorithm","MolHash-V3 (68.7B) · déterministe bit-à-bit":"MolHash-V3 (68.7B) · bit-exact deterministic",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer",
    "Recherche instantanée par adresse (":"Instant lookup by address (",
    "), hash de transaction, hash de bloc ou hauteur":"), transaction hash, block hash, or height",
    "Hauteur de Chaîne":"Chain Height","Blocs confirmés":"Confirmed blocks","En attente":"Pending",
    "Derniers Blocs":"Latest Blocks","Vue complète →":"Full view →","Activité & Transactions Récentes":"Recent Activity & Transactions",
    "Adresse":"Address","Ouvrir":"Open","Aucune transaction.":"No transactions.","Fiche Adresse":"Address Record",
    "Stats Mineur →":"Miner Stats →","Fiche Transaction":"Transaction Record","Expéditeur":"Sender","Destinataire":"Recipient",
    "Frais":"Fee","Statut / Bloc":"Status / Block","Bloc introuvable.":"Block not found.","Transaction introuvable.":"Transaction not found.",
    // Science (/science)
    "Criblage déterministe MolHash-V3 · Recertification 3D AutoDock Vina 1.2.7 + filtres médicinaux RDKit (PAINS, Brenk, Lipinski, Veber)":"Deterministic MolHash-V3 screening · AutoDock Vina 1.2.7 3D recertification + RDKit medicinal filters (PAINS, Brenk, Lipinski, Veber)",
    "Export CSV":"Export CSV","Cadre Méthodologique & Transparence":"Methodological Framework & Transparency",
    "Les scores AutoDock Vina 1.2.7 et les métriques de criblage sont des":"AutoDock Vina 1.2.7 scores and screening metrics are",
    "prédictions informatiques":"computational predictions",
    "de priorisation de candidats ; ils ne prouvent pas une efficacité clinique et nécessitent des validations expérimentales en laboratoire (":"for candidate prioritization; they do not prove clinical efficacy and require experimental laboratory validation (",
    "Cibles PDB":"PDB Targets","Certifiées Vina":"Vina Certified","Analysées 3D":"3D Analyzed",
    "Blocs Scientifiques":"Scientific Blocks","Candidats on-chain":"On-chain candidates","Meilleur Score Vina":"Best Vina Score",
    "Plus négatif = plus fort":"More negative = stronger",
    "Sélectionne une molécule dans le catalogue ci-dessous pour inspecter sa structure 3D (.SDF)":"Select any molecule in the catalog below to inspect its 3D structure (.SDF)",
    "Visualiseur 3D WebGL (3Dmol.js · Protéine PDB + Ligand)":"WebGL 3D Viewer (3Dmol.js · PDB Protein + Ligand)",
    "Protéine PDB: OFF":"PDB Protein: OFF","Protéine PDB: ON":"PDB Protein: ON","Rotation":"Spin",
    "Détails & Contexte de Docking":"Docking Details & Context","Clique sur une ligne du catalogue":"Click a row in the catalog",
    "Citation BibTeX :":"BibTeX Citation:","Catalogue Moléculaire (Clique sur une ligne pour la voir en 3D)":"Molecular Catalog (Click any row to inspect in 3D)",
    "Toutes":"All","Certifiées uniquement":"Certified only","Famille & SMILES":"Family & SMILES",
    "Filtres Médicinaux":"Medicinal Filters","Exports":"Exports","Voir 3D":"View 3D",
    "10 Cibles Thérapeutiques PDB":"10 Therapeutic PDB Targets","Rotation déterministe sur chaque bloc CuraHash":"Deterministic rotation on every CuraHash block",
    "Scientific Evidence — Méthodologie, Cibles PDB & Reproductibilité":"Scientific Evidence — Methodology, PDB Targets & Reproducibility",
    "PROTOCOLE & LOGICIELS":"PROTOCOL & SOFTWARE","Pipeline déterministe vérifiable":"Verifiable Deterministic Pipeline",
    "1. Criblage déterministe":"1. Deterministic screening","MolHash-V3 (68,7 Md combinaisons)":"MolHash-V3 (68.7B combinations)",
    "lié au consensus PoUW.":"bound to PoUW consensus.","2. Conformères 3D & filtres médicinaux":"2. 3D conformers & medicinal filters",
    "3. Recertification 3D indépendante par":"3. Independent 3D recertification with",
    "sur les structures cristallographiques RCSB PDB officielles.":"against official RCSB PDB crystal structures.",
    "VALIDATION STATISTIQUE & LIMITES":"STATISTICAL VALIDATION & LIMITS","Contexte ChEMBL & contrôle négatif":"ChEMBL Context & Negative Control",
    "Les benchmarks internes contre des composés actifs ChEMBL et leurres physico-chimiques (":"Internal benchmarks against ChEMBL active compounds and physicochemical decoys (",
    ") servent uniquement à calibrer la fonction de score. Un":") are used solely to calibrate the scoring function. A",
    "ROC-AUC élevé sur un petit échantillon ciblé":"high ROC-AUC on a small targeted calibration set",
    "reflète une séparation sur ce jeu de calibration,":"reflects separation on that calibration set,",
    "pas une généralisation universelle ni une preuve clinique":"not universal generalization or clinical proof",
    ". Toute molécule candidate reste un résultat":". Every candidate molecule remains an",
    "devant être synthétisé et testé en laboratoire (":"requiring chemical synthesis and laboratory testing (",
    "Structure Cristallographique (RCSB PDB)":"Crystal Structure (RCSB PDB)","Fichier 3D Local":"Local 3D File","Source Officielle":"Official Source",
    "Ribosome 50S / cible antibactérienne":"50S Ribosome / antibacterial target",
    "Protéase NS2B-NS3 (Flavivirus / Dengue)":"NS2B-NS3 Protease (Flavivirus / Dengue)",
    "Enzyme cible antimicrobienne (RCSB 3IUT)":"Antimicrobial target enzyme (RCSB 3IUT)",
    "Cible bactérienne à haute priorité (RCSB 3QGT)":"High-priority bacterial target (RCSB 3QGT)",
    "Cible enzymatique pathogène (RCSB 3UE3)":"Pathogen enzymatic target (RCSB 3UE3)",
    "Cible structurale validée (RCSB 3UHM)":"Validated structural target (RCSB 3UHM)",
    "Cible protéique antibactérienne (RCSB 4K4O)":"Antibacterial protein target (RCSB 4K4O)",
    "(Tuberculose)":"(Tuberculosis)",
    "Cible protéique validée (RCSB 5E1L)":"Validated protein target (RCSB 5E1L)",
    "Protéase principale Mpro (SARS-CoV-2)":"Main Protease Mpro (SARS-CoV-2)",
    "Propriétés":"Properties","Filtres RDKit":"RDKit Filters","Logiciels":"Software","Données 3D":"3D Data",".PDB Protéine":".PDB Protein",
    "Meilleure affinité":"Best affinity","Candidats":"Candidates","Score Vina 1.2.7":"Vina 1.2.7 Score"
  };
  const CH_EN_TO_FR = {
    "Turning Computing Power Into Scientific Discovery.":"Transformer la Puissance de Calcul en Découverte Scientifique.",
    "CuraHash is a decentralized scientific computing network transforming distributed GPU power into verifiable molecular research.":"CuraHash est un réseau de calcul scientifique décentralisé qui transforme la puissance GPU distribuée en recherche moléculaire vérifiable.",
    "Start Mining":"Commencer à miner","Explore Scientific Results":"Explorer les Résultats Scientifiques",
    "Network Hashrate":"Hashrate Réseau","Active Miners":"Mineurs Actifs","Active Workers":"Workers Actifs",
    "Blocks Mined":"Blocs Minés","Docking Certified":"Docking Certifié","Total Rewards":"Récompenses Totales",
    "Mining Operations Dashboard":"Tableau de Bord Opérations Minage",
    "Scientific Research Explorer":"Explorateur de Recherche Scientifique",
    "In-silico computational research · Not clinically validated medicines":"Recherche informatique in silico · Ne constitue pas un médicament validé cliniquement",
    "Loading…":"Chargement…","No data":"Aucune donnée"
  };
  const CH_PH_EN = {
    "Filtrer adresse ou worker…":"Filter address or worker…",
    "Suivre mon adresse cura1… (page dédiée)":"Track my cura1… address (dedicated page)",
    "Adresse cura1..., hash TX, hash de bloc ou hauteur (ex: 120)…":"cura1... address, TX hash, block hash, or height (e.g. 120)…",
    "Filtrer PDB, famille ou SMILES…":"Filter PDB, family, or SMILES…",
    "Rechercher par hauteur (#120) ou hash…":"Search by height (#120) or hash…"
  };
  function chTranslateDynamic(txt, lang){
    if(lang === 'en'){
      return txt
        .replace(/Bloc #/g, 'Block #')
        .replace(/Dernier #/g, 'Latest #')
        .replace(/ shares acceptés/g, ' shares accepted')
        .replace(/ nœuds P2P/g, ' P2P nodes')
        .replace(/Moy\. (\d+) s \/ bloc/g, 'Avg. $1 s / block')
        .replace(/il y a (\d+ [smhj])/g, '$1 ago')
        .replace(/Rejets : /g, 'Rejected: ')
        .replace(/ en ligne \/ (\d+) worker\(s\)/g, ' online / $1 worker(s)')
        .replace(/Part Mainnet ≈ /g, 'Mainnet Share ≈ ')
        .replace(/Part Testnet au prorata/g, 'Pro-rata Testnet share')
        .replace(/\/ 20 000 blocs/g, '/ 20,000 blocks')
        .replace(/ points réels · Pic /g, ' real points · Peak ')
        .replace(/Évolution Difficulté LWMA \(/g, 'LWMA Difficulty Evolution (')
        .replace(/ blocs · Pic /g, ' blocks · Peak ')
        .replace(/\/ bloc PPLNS/g, '/ PPLNS block');
    }
    return txt;
  }
  const CH_ORIG = new WeakMap();
  const CH_LAST = new WeakMap();
  const CH_PH_ORIG = new WeakMap();
  function applyChLang(lang){
    document.documentElement.lang = lang;
    localStorage.setItem('cura_lang', lang);
    document.querySelectorAll('.ch-lang-btn').forEach(b=> b.classList.toggle('active', b.getAttribute('data-lang')===lang));
    const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    let n;
    while((n = w.nextNode())){
      if(!n.parentElement || /^(SCRIPT|STYLE|TEXTAREA|INPUT)$/.test(n.parentElement.tagName)) continue;
      const cur = n.nodeValue;
      if(!CH_ORIG.has(n) || (CH_LAST.has(n) && cur !== CH_LAST.get(n))) CH_ORIG.set(n, cur);
      const orig = CH_ORIG.get(n);
      const trimmed = orig.trim();
      let target;
      if(lang === 'fr'){
        const mapped = CH_EN_TO_FR[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : orig;
      } else {
        const mapped = CH_FR_TO_EN[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : chTranslateDynamic(orig, 'en');
      }
      if(n.nodeValue !== target) n.nodeValue = target;
      CH_LAST.set(n, target);
    }
    document.querySelectorAll('input[placeholder]').forEach(inp=>{
      if(!CH_PH_ORIG.has(inp)) CH_PH_ORIG.set(inp, inp.placeholder);
      const orig = CH_PH_ORIG.get(inp);
      inp.placeholder = lang === 'en' ? (CH_PH_EN[orig] || orig) : orig;
    });
  }
  window.__chSetLang = applyChLang;
  const initLang = localStorage.getItem('cura_lang') || 'fr';
  setTimeout(()=>applyChLang(initLang), 100);
  setInterval(()=>{
    const l = localStorage.getItem('cura_lang') || 'fr';
    if(l === 'en') applyChLang('en');
  }, 2500);

  // Zero-dependency, 100% CSP-safe interactive 3D MOL/SDF Molecular Renderer (real 3D X/Y/Z atoms + bonds)
  window.chMol3D = function(container, sdfText, opts){
    opts = opts || {};
    const lines = String(sdfText||'').split(String.fromCharCode(10));
    if(lines.length < 5) return null;
    const counts = lines[3] || '';
    const nAtoms = parseInt(counts.slice(0,3).trim(), 10) || 0;
    const nBonds = parseInt(counts.slice(3,6).trim(), 10) || 0;
    if(!nAtoms) return null;
    const rawAtoms = [], rawBonds = [], countsEl = {};
    for(let i=0;i<nAtoms;i++){
      const L = lines[4+i] || '';
      const x = parseFloat(L.slice(0,10)), y = parseFloat(L.slice(10,20)), z = parseFloat(L.slice(20,30));
      const el = (L.slice(31,34).trim() || 'C').toUpperCase();
      if(!isFinite(x)) continue;
      countsEl[el] = (countsEl[el]||0) + 1;
      rawAtoms.push({x,y,z,el});
    }
    if(!rawAtoms.length) return null;
    for(let i=0;i<nBonds;i++){
      const L = lines[4+nAtoms+i] || '';
      const a = (parseInt(L.slice(0,3).trim(),10)||0)-1;
      const b = (parseInt(L.slice(3,6).trim(),10)||0)-1;
      const ord = parseInt(L.slice(6,9).trim(),10)||1;
      if(a>=0 && b>=0 && a<rawAtoms.length && b<rawAtoms.length) rawBonds.push({a,b,ord});
    }
    // Hide hydrogens by default (standard medicinal chemistry 3D view: PyMOL/ChimeraX) so each scaffold's rings & heteroatoms stand out clearly
    const mapIdx = new Array(rawAtoms.length).fill(-1);
    const atoms = [], bonds = [];
    let cx=0, cy=0, cz=0;
    rawAtoms.forEach((a,idx)=>{
      if(a.el === 'H') return;
      mapIdx[idx] = atoms.length;
      atoms.push({x:a.x, y:a.y, z:a.z, el:a.el});
      cx+=a.x; cy+=a.y; cz+=a.z;
    });
    if(!atoms.length) return null;
    cx/=atoms.length; cy/=atoms.length; cz/=atoms.length;
    let maxR = 1;
    atoms.forEach(a=>{ a.x-=cx; a.y-=cy; a.z-=cz; const r=Math.hypot(a.x,a.y,a.z); if(r>maxR) maxR=r; });
    rawBonds.forEach(b=>{
      const na = mapIdx[b.a], nb = mapIdx[b.b];
      if(na>=0 && nb>=0) bonds.push({a:na, b:nb, ord:b.ord});
    });
    const orderEl = ['C','H','N','O','F','CL','BR','S','P'];
    const formula = orderEl.filter(e=>countsEl[e]).map(e => (e.length>1?e[0]+e.slice(1).toLowerCase():e) + (countsEl[e]>1?countsEl[e]:'')).join('');
    const hudTxt = `${formula} · ${atoms.length} atomes lourds · ${bonds.length} liaisons (H masqués)`;
    const COL = {C:'#35D9E8', N:'#3185FF', O:'#EF4444', S:'#F59E0B', F:'#32D583', CL:'#32D583', BR:'#A78BFA', P:'#F97316', H:'#94A3B8'};
    const RAD = {C:0.42, N:0.40, O:0.39, S:0.48, F:0.36, CL:0.46, H:0.24};
    container.innerHTML = '';
    const cv = document.createElement('canvas');
    cv.style.cssText = 'width:100%;height:100%;display:block;cursor:grab';
    container.appendChild(cv);
    const ctx = cv.getContext('2d');
    let rx = 0.35, ry = 0.4, zoom = 1.0, spin = opts.spin !== false, style = opts.style || 'stick';
    let drag = false, lx = 0, ly = 0, raf = 0;

    cv.onpointerdown = e => { drag = true; lx = e.clientX; ly = e.clientY; cv.style.cursor='grabbing'; cv.setPointerCapture(e.pointerId); };
    cv.onpointerup = () => { drag = false; cv.style.cursor='grab'; };
    cv.onpointermove = e => { if(!drag) return; ry += (e.clientX-lx)*0.01; rx += (e.clientY-ly)*0.01; lx=e.clientX; ly=e.clientY; };
    cv.onwheel = e => { e.preventDefault(); zoom = Math.max(0.55, Math.min(2.2, zoom * (e.deltaY>0 ? 0.92 : 1.08))); };

    function frame(){
      const dpr = window.devicePixelRatio || 1;
      const w = container.clientWidth || 420, h = container.clientHeight || 340;
      if(cv.width !== Math.round(w*dpr) || cv.height !== Math.round(h*dpr)){ cv.width = Math.round(w*dpr); cv.height = Math.round(h*dpr); }
      ctx.setTransform(dpr,0,0,dpr,0,0);
      const bg = ctx.createRadialGradient(w*0.5,h*0.45,10,w*0.5,h*0.5,Math.max(w,h)*0.65);
      bg.addColorStop(0,'#122238'); bg.addColorStop(1,'#080D18');
      ctx.fillStyle = bg; ctx.fillRect(0,0,w,h);

      if(spin && !drag) ry += 0.008;
      const sx = Math.sin(rx), cxr = Math.cos(rx), sy = Math.sin(ry), cyr = Math.cos(ry);
      const scale = (Math.min(w,h) * 0.37 / maxR) * zoom;
      const proj = atoms.map(a=>{
        const x1 = a.x*cyr + a.z*sy, z1 = -a.x*sy + a.z*cyr;
        const y2 = a.y*cxr - z1*sx, z2 = a.y*sx + z1*cxr;
        const p = 1 / (1 - z2/(maxR*4.5));
        return {x: w/2 + x1*scale*p, y: h/2 - y2*scale*p, z: z2, p, el: a.el};
      });

      const items = [];
      bonds.forEach(b=> items.push({t:'b', z:(proj[b.a].z+proj[b.b].z)/2, b}));
      proj.forEach((p,i)=> items.push({t:'a', z:p.z, p, i}));
      items.sort((u,v)=> u.z - v.z);

      items.forEach(it=>{
        if(it.t==='b'){
          const p1 = proj[it.b.a], p2 = proj[it.b.b];
          const dx = p2.x-p1.x, dy = p2.y-p1.y, len = Math.hypot(dx,dy)||1;
          const nx = -dy/len*2.3, ny = dx/len*2.3;
          ctx.strokeStyle = style==='surface' ? 'rgba(139,155,178,0.45)' : 'rgba(148,163,184,0.72)';
          ctx.lineWidth = Math.max(1.5, 2.8 * ((p1.p+p2.p)/2));
          ctx.lineCap = 'round';
          if(it.b.ord === 2){
            ctx.beginPath(); ctx.moveTo(p1.x+nx,p1.y+ny); ctx.lineTo(p2.x+nx,p2.y+ny); ctx.stroke();
            ctx.beginPath(); ctx.moveTo(p1.x-nx,p1.y-ny); ctx.lineTo(p2.x-nx,p2.y-ny); ctx.stroke();
          } else {
            ctx.beginPath(); ctx.moveTo(p1.x,p1.y); ctx.lineTo(p2.x,p2.y); ctx.stroke();
          }
        } else {
          const p = it.p, col = COL[p.el] || '#35D9E8';
          const baseR = (RAD[p.el] || 0.4) * scale * p.p * (style==='surface' ? 1.85 : 0.72);
          if(style==='surface'){
            ctx.fillStyle = col + '26';
            ctx.beginPath(); ctx.arc(p.x, p.y, baseR, 0, Math.PI*2); ctx.fill();
            ctx.strokeStyle = col + '55'; ctx.lineWidth = 1; ctx.stroke();
          } else {
            const g = ctx.createRadialGradient(p.x-baseR*0.32, p.y-baseR*0.32, baseR*0.1, p.x, p.y, baseR);
            g.addColorStop(0, '#FFFFFF'); g.addColorStop(0.28, col); g.addColorStop(1, '#081222');
            ctx.fillStyle = g;
            ctx.beginPath(); ctx.arc(p.x, p.y, Math.max(3, baseR), 0, Math.PI*2); ctx.fill();
            if(p.el !== 'C' && baseR > 5.5){
              ctx.fillStyle = '#FFFFFF';
              ctx.font = '700 ' + Math.round(Math.min(11, baseR*1.1)) + 'px monospace';
              ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
              ctx.fillText(p.el, p.x, p.y + 0.5);
            }
          }
        }
      });
      ctx.fillStyle = 'rgba(139,155,178,0.85)';
      ctx.font = '11px monospace';
      ctx.textAlign = 'left'; ctx.textBaseline = 'top';
      ctx.fillText(hudTxt, 12, 10);
      raf = requestAnimationFrame(frame);
    }
    frame();
    return {
      setStyle: s => { style = s; },
      toggleSpin: () => { spin = !spin; },
      reset: () => { rx = 0.35; ry = 0.4; zoom = 1.0; },
      destroy: () => cancelAnimationFrame(raf)
    };
  };
})();
</script>
<script>
let allWorkers = [], curBlocks = [], sortKey = 'hashrate', sortDir = -1, curTf = '1h', hrHistory = [];

function openMiner(){
  const a = (document.getElementById('addrGo').value||'').trim();
  if(!a) return;
  location.href = '/miner?addr=' + encodeURIComponent(a);
}
function sortW(k){
  if(sortKey === k) sortDir *= -1; else { sortKey = k; sortDir = -1; }
  renderWorkers();
}
function setTf(tf, btn){
  curTf = tf;
  document.querySelectorAll('#tfTabs .ch-tab').forEach(b=>b.classList.remove('active'));
  if(btn) btn.classList.add('active');
  renderChart();
}

function renderWorkers(){
  const q = (document.getElementById('wFilter').value||'').trim().toLowerCase();
  const rows = allWorkers.filter(w=> !q || (w.worker||'').toLowerCase().includes(q) || (w.address||'').toLowerCase().includes(q));
  rows.sort((a,b)=>{
    const va = sortKey==='hashrate' ? Number(a.est_hashrate_lps||a.reported_hashrate_lps||0)
             : sortKey==='shares' ? (String(a.mode||'').toLowerCase()==='solo' ? Number(a.solo_blocks||0) : Number(a.shares_accepted||0))
             : String(a[sortKey]||'');
    const vb = sortKey==='hashrate' ? Number(b.est_hashrate_lps||b.reported_hashrate_lps||0)
             : sortKey==='shares' ? (String(b.mode||'').toLowerCase()==='solo' ? Number(b.solo_blocks||0) : Number(b.shares_accepted||0))
             : String(b[sortKey]||'');
    return va < vb ? -sortDir : (va > vb ? sortDir : 0);
  });
  document.getElementById('wBadge').textContent = rows.length;
  const pplnsRows = rows.filter(w => String(w.mode||'').toLowerCase() !== 'solo');
  const soloRows = rows.filter(w => String(w.mode||'').toLowerCase() === 'solo');
  const fmtRow = (w, isSolo) => {
    const hr = Number(w.est_hashrate_lps || w.reported_hashrate_lps || 0);
    const diffTxt = isSolo ? 'Réseau' : Number(w.current_share_diff||w.share_difficulty||64).toLocaleString();
    const rej = Number(w.shares_rejected||0);
    const acc = Number(w.shares_accepted||0);
    const sb = Number(w.solo_blocks||0);
    const workCell = isSolo
      ? `${sb.toLocaleString()} <span class="muted">bloc${sb>1?'s':''}</span>`
      : `${acc.toLocaleString()} <span class="muted">/ ${rej}</span>`;
    return `<tr>
      <td class="mono"><strong>${w.worker||'rig'}</strong></td>
      <td class="mono"><a href="/miner?addr=${encodeURIComponent(w.address||'')}">${chShort(w.address,12,6)}</a></td>
      <td class="mono muted">${isSolo ? 'SOLO' : 'PPLNS'}</td>
      <td class="mono">${chFmtHash(hr)}</td>
      <td class="mono muted">${diffTxt}</td>
      <td class="mono">${workCell}</td>
      <td class="muted">${chAgo(w.last_seen)}</td>
    </tr>`;
  };
  let html = '';
  if (pplnsRows.length) {
    html += `<tr style="background:rgba(255,255,255,0.03)"><td colspan="7" class="small muted" style="font-weight:700;letter-spacing:.04em;text-transform:uppercase;padding:8px 12px">PPLNS (${pplnsRows.length})</td></tr>`;
    html += pplnsRows.map(w => fmtRow(w, false)).join('');
  }
  if (soloRows.length) {
    html += `<tr style="background:rgba(255,255,255,0.03)"><td colspan="7" class="small muted" style="font-weight:700;letter-spacing:.04em;text-transform:uppercase;padding:8px 12px">SOLO (${soloRows.length})</td></tr>`;
    html += soloRows.map(w => fmtRow(w, true)).join('');
  }
  document.getElementById('wBody').innerHTML = html || '<tr><td colspan="7" class="muted">Aucun worker actif.</td></tr>';
}

function renderChart(){
  const el = document.getElementById('poolChart');
  if(curTf === 'diff'){
    const blks = curBlocks.slice(0, 25).reverse().filter(b=>Number(b.difficulty||0)>0);
    if(blks.length < 2){
      el.innerHTML = '<div style="display:flex;align-items:center;justify-content:center;height:100%" class="muted small">Collecte de la difficulté…</div>';
      return;
    }
    const W=600, H=210, padL=68, padR=14, padT=14, padB=24;
    const vals = blks.map(b=>Number(b.difficulty||0));
    const maxV = Math.max(...vals, 1), minV = Math.min(...vals) * 0.9;
    const span = Math.max(maxV - minV, 1);
    const X = i => padL + (i/(blks.length-1))*(W-padL-padR);
    const Y = v => H-padB - ((v-minV)/span)*(H-padT-padB);
    const poly = blks.map((b,i)=>`${X(i).toFixed(1)},${Y(Number(b.difficulty)).toFixed(1)}`).join(' ');
    const area = `${X(0).toFixed(1)},${H-padB} ` + poly + ` ${X(blks.length-1).toFixed(1)},${H-padB}`;
    el.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none">
      <defs><linearGradient id="chDiffArea" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#9B7CFF" stop-opacity="0.32"/><stop offset="100%" stop-color="#9B7CFF" stop-opacity="0.0"/></linearGradient></defs>
      <line x1="${padL}" y1="${padT}" x2="${W-padR}" y2="${padT}" stroke="#22324B" stroke-dasharray="3 3"/>
      <line x1="${padL}" y1="${H-padB}" x2="${W-padR}" y2="${H-padB}" stroke="#22324B"/>
      <polygon points="${area}" fill="url(#chDiffArea)"/>
      <polyline points="${poly}" fill="none" stroke="#9B7CFF" stroke-width="2.2"/>
      <text x="6" y="${padT+8}" fill="#8B9BB2" font-size="10" font-family="JetBrains Mono">${(maxV/1e6).toFixed(1)}M</text>
      <text x="6" y="${H-padB}" fill="#8B9BB2" font-size="10" font-family="JetBrains Mono">${(minV/1e6).toFixed(1)}M</text>
    </svg>`;
    document.getElementById('chartSub').textContent = `Évolution Difficulté LWMA (${blks.length} blocs · Pic ${(maxV/1e6).toFixed(2)}M)`;
    return;
  }
  const now = Date.now()/1000;
  const winSec = curTf==='1h'?3600 : curTf==='24h'?86400 : curTf==='7d'?604800 : 2592000;
  const pts = hrHistory.filter(p=>p.t >= now - winSec);
  const data = pts.length >= 2 ? pts : hrHistory;
  if(data.length < 2){
    el.innerHTML = '<div style="display:flex;align-items:center;justify-content:center;height:100%" class="muted small">Collecte des mesures réelles en cours…</div>';
    return;
  }
  const W=600, H=210, padL=74, padR=14, padT=14, padB=24;
  const vals = data.map(d=>d.v);
  const rawMax = Math.max(...vals, 1);
  const rawMin = Math.min(...vals);
  const maxV = rawMax * 1.06;
  const minV = rawMax > rawMin * 1.05 ? Math.max(0, rawMin * 0.88) : 0;
  const spanV = Math.max(maxV - minV, 1);
  const minT = data[0].t, maxT = Math.max(data[data.length-1].t, minT+1);
  const X = t => padL + ((t-minT)/(maxT-minT))*(W-padL-padR);
  const Y = v => H-padB - ((v-minV)/spanV)*(H-padT-padB);
  const poly = data.map(d=>`${X(d.t).toFixed(1)},${Y(d.v).toFixed(1)}`).join(' ');
  const area = `${X(minT).toFixed(1)},${H-padB} ` + poly + ` ${X(maxT).toFixed(1)},${H-padB}`;
  const midV = (maxV + minV) / 2;
  el.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none">
    <defs><linearGradient id="chArea" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#3185FF" stop-opacity="0.32"/><stop offset="100%" stop-color="#35D9E8" stop-opacity="0.0"/></linearGradient></defs>
    <line x1="${padL}" y1="${padT}" x2="${W-padR}" y2="${padT}" stroke="#22324B" stroke-dasharray="3 3"/>
    <line x1="${padL}" y1="${(H-padB+padT)/2}" x2="${W-padR}" y2="${(H-padB+padT)/2}" stroke="#22324B" stroke-dasharray="3 3"/>
    <line x1="${padL}" y1="${H-padB}" x2="${W-padR}" y2="${H-padB}" stroke="#22324B"/>
    <polygon points="${area}" fill="url(#chArea)"/>
    <polyline points="${poly}" fill="none" stroke="#35D9E8" stroke-width="2.2"/>
    <text x="4" y="${padT+8}" fill="#8B9BB2" font-size="10" font-family="JetBrains Mono">${chFmtHash(rawMax)}</text>
    <text x="4" y="${(H-padB+padT)/2+3}" fill="#8B9BB2" font-size="10" font-family="JetBrains Mono">${chFmtHash(midV)}</text>
    <text x="4" y="${H-padB}" fill="#8B9BB2" font-size="10" font-family="JetBrains Mono">${chFmtHash(minV)}</text>
  </svg>`;
  document.getElementById('chartSub').textContent = `${data.length} points réels · Pic ${chFmtHash(rawMax)}`;
}

function renderBlockChart(){
  const el = document.getElementById('blkChart');
  const blks = curBlocks.slice(0, 25).reverse();
  if(blks.length < 2){
    el.innerHTML = '<div style="display:flex;align-items:center;justify-content:center;height:100%" class="muted small">No data</div>';
    return;
  }
  const W=600, H=210, padL=36, padR=12, padT=16, padB=24;
  const intervals = blks.map((b,i)=> i===0 ? 60 : Math.max(5, Math.min(300, (b.timestamp - blks[i-1].timestamp))));
  const maxI = Math.max(...intervals, 60);
  const bw = (W - padL - padR) / blks.length;
  const bars = blks.map((b,i)=>{
    const isP = Number(b.payouts||1) > 1;
    const h = Math.max(6, (intervals[i]/maxI)*(H-padT-padB));
    const x = padL + i*bw + 2;
    const y = H - padB - h;
    const col = isP ? '#35D9E8' : '#F59E0B';
    return `<rect x="${x.toFixed(1)}" y="${y.toFixed(1)}" width="${Math.max(4, bw-4).toFixed(1)}" height="${h.toFixed(1)}" rx="3" fill="${col}" fill-opacity="0.85"><title>#${b.height} (${isP?'PPLNS':'SOLO'}) · ${intervals[i]}s</title></rect>`;
  }).join('');
  el.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none">
    <line x1="${padL}" y1="${padT}" x2="${W-padR}" y2="${padT}" stroke="#22324B" stroke-dasharray="3 3"/>
    <line x1="${padL}" y1="${H-padB}" x2="${W-padR}" y2="${H-padB}" stroke="#22324B"/>
    ${bars}
    <text x="4" y="${padT+8}" fill="#8B9BB2" font-size="10" font-family="JetBrains Mono">${maxI}s</text>
    <text x="4" y="${H-padB}" fill="#8B9BB2" font-size="10" font-family="JetBrains Mono">0s</text>
  </svg>`;
}

async function loadPool(){
  try {
    const [info, net, ps, pw, blks, tr] = await Promise.all([
      fetch('/api/info').then(r=>r.json()),
      fetch('/api/network/stats').then(r=>r.json()).catch(()=>({})),
      fetch('/api/pool/stats').then(r=>r.json()),
      fetch('/api/pool/workers').then(r=>r.json()),
      fetch('/api/blocks').then(r=>r.json()),
      fetch('/api/treasury').then(r=>r.json()).catch(()=>({})),
    ]);
    const nowSec = Math.floor(Date.now()/1000);
    allWorkers = (pw.workers || []).filter(w => (nowSec - Number(w.last_seen||0)) <= 1800);
    const sumWorkersH = allWorkers.reduce((s,w)=> s + Number(w.reported_hashrate_lps || w.est_hashrate_lps || 0), 0);
    const uniqMiners = new Set(allWorkers.map(w=>w.address).filter(Boolean)).size;
    const poolH = Number((net.nodes && net.nodes[0] && net.nodes[0].pool_hashrate_lps) || sumWorkersH || ps.est_pool_hashrate_lps || 0);
    const netH = Number(net.total_hashrate_lps || info.network_hashrate_lps || poolH);
    const nMiners = uniqMiners;
    const nWorkers = allWorkers.length;
    document.getElementById('pNetHash').textContent = chFmtHash(netH);
    document.getElementById('pNetNodes').textContent = (net.total_nodes || 1) + ' nœuds P2P';
    document.getElementById('pPoolHash').textContent = chFmtHash(poolH);
    document.getElementById('pShares').textContent = Number(ps.total_shares_accepted||0).toLocaleString() + ' shares acceptés';
    document.getElementById('pWorkers').textContent = `${nMiners} / ${nWorkers}`;
    document.getElementById('pDiff').textContent = Number(info.difficulty||0).toLocaleString();
    document.getElementById('pHeight').textContent = 'Bloc #' + Number(info.height||0).toLocaleString();
    document.getElementById('pBlkPplns').textContent = Number(blks.total_pplns||0).toLocaleString();
    document.getElementById('pBlkPplnsSub').textContent = blks.last_pplns ? 'Dernier #' + blks.last_pplns.height : '—';
    document.getElementById('pBlkSolo').textContent = Number(blks.total_solo||0).toLocaleString();
    document.getElementById('pBlkSoloSub').textContent = blks.last_solo ? 'Dernier #' + blks.last_solo.height : '—';
    document.getElementById('pTreas').textContent = Number(tr.balance_cura||0).toFixed(2) + ' tCURA';

    const h = Number(info.height||0);
    const pct = Math.min(100, (h/20000)*100);
    document.getElementById('pTnPct').textContent = `#${h.toLocaleString()} / 20 000 blocs (${pct.toFixed(2)} %)`;
    document.getElementById('pTnBar').style.width = Math.max(1, pct) + '%';

    curBlocks = blks.blocks || [];
    renderWorkers();
    renderBlockChart();

    if(curBlocks.length >= 2){
      const dt = (curBlocks[0].timestamp - curBlocks[curBlocks.length-1].timestamp) / (curBlocks.length - 1);
      if(dt > 0) document.getElementById('pAvgTime').textContent = 'Moy. ' + Math.round(dt) + ' s / bloc';
    }
    try {
      const hh = await fetch('/api/pool/hashrate-history').then(r=>r.json()).catch(()=>({points:[]}));
      const srvPts = (hh.points || []).map(p=>({t: Number(p.t), v: Number(p.net || p.pool || 0)})).filter(p=>p.v>0);
      const curDiff = Number(info.difficulty || (curBlocks[0] && curBlocks[0].difficulty) || 1);
      const basePts = [];
      if(curBlocks.length >= 2 && curDiff > 0 && netH > 0){
        const earliestSrv = srvPts.length ? srvPts[0].t : Infinity;
        curBlocks.slice().reverse().forEach(b=>{
          const bt = Number(b.timestamp||0);
          const bd = Number(b.difficulty||0);
          if(bt > 0 && bd > 0 && bt < earliestSrv - 15){
            basePts.push({t: bt, v: netH * (bd / curDiff)});
          }
        });
      }
      hrHistory = [...basePts, ...srvPts];
    } catch(_){}
    hrHistory.push({t: Date.now()/1000, v: netH || poolH});
    if(hrHistory.length > 360) hrHistory = hrHistory.slice(-360);
    renderChart();

    document.getElementById('rBody').innerHTML = curBlocks.slice(0,15).map(b=>{
      const isP = Number(b.payouts||1) > 1;
      return `<tr class="clickable" onclick="location.href='/blocks?h=${b.height}'">
        <td class="mono"><strong>#${b.height}</strong></td>
        <td>${isP?'<span class="ch-badge ch-badge-cyan">PPLNS</span>':'<span class="ch-badge ch-badge-amber">SOLO</span>'}</td>
        <td class="mono"><a href="/miner?addr=${encodeURIComponent(b.miner||'')}" onclick="event.stopPropagation()">${chShort(b.miner,12,6)}</a></td>
        <td class="mono c-green">${b.reward_cura!=null?Number(b.reward_cura).toFixed(2)+' CURA':'10.00 CURA'}</td>
        <td class="mono">${b.target_id||'—'}</td>
        <td class="mono c-purple">${b.affinity_kcal!=null?Number(b.affinity_kcal).toFixed(2)+' kcal/mol':'—'}</td>
        <td class="muted">${chAgo(b.timestamp)}</td>
      </tr>`;
    }).join('') || '<tr><td colspan="7" class="muted">No data</td></tr>';
  } catch(e){ console.error(e); }
}
loadPool();
setInterval(loadPool, 10000);
</script>
</body>
</html>"###;

const BLOCKS_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Blocs Minés &amp; Preuves Scientifiques — CuraHash</title>
<link rel="stylesheet" href="/theme.css">
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-brand-tag">Testnet</span>
    </a>
    <div class="ch-links" id="chNavLinks"><a href="/" class="">Accueil</a><a href="/pool" class="">Minage</a><a href="/blocks" class="active">Blocs</a><a href="/explorer" class="">Explorateur</a><a href="/science" class="">Science</a><a href="/research-observatory" class="">Observatory</a><a href="/wallet" class="">Wallet</a><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Docs</a><a href="#contact" onclick="openChContact(event)">Contact</a></div>
    <div class="ch-nav-right">
      <div class="ch-net-pill" id="chNetPill"><span class="ch-dot"></span><span class="mono" id="chNavHeight">Testnet Live</span></div>
      <div class="ch-lang">
        <button class="ch-lang-btn active" data-lang="fr" onclick="window.__chSetLang&&window.__chSetLang('fr')">FR</button>
        <button class="ch-lang-btn" data-lang="en" onclick="window.__chSetLang&&window.__chSetLang('en')">EN</button>
      </div>
      <a class="ch-btn ch-btn-primary ch-nav-cta" href="/pool">Start Mining</a>
      <button class="ch-nav-burger" aria-label="Menu" onclick="document.getElementById('chNavLinks').classList.toggle('open')">&#9776;</button>
    </div>
  </nav>
</header>
<div id="ch-node-update-banner" style="background:linear-gradient(90deg,rgba(245,158,11,.18),rgba(239,68,68,.16),rgba(245,158,11,.18));border-bottom:1px solid rgba(245,158,11,.45);color:#fef3c7;padding:10px 16px;font-size:13px;line-height:1.45;text-align:center;">
  <div style="max-width:1200px;margin:0 auto;display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:8px 14px;">
    <span style="background:#f59e0b;color:#0b1120;font-weight:800;padding:2px 8px;border-radius:999px;font-size:11px;letter-spacing:.04em;">NODE OPERATORS / OPÉRATEURS DE NŒUDS</span>
    <span><strong>Rotation des maladies active (#2120+ · Cancer → Alzheimer → Parkinson → AMR) :</strong> mettez à jour votre nœud (<code style="background:rgba(15,23,42,.7);padding:2px 6px;border-radius:4px;color:#fde68a;">git pull &amp;&amp; cargo build --release --bin cura-node</code>) · <em>Node operators: please rebuild cura-node to stay synced.</em> <span style="color:#86efac;font-weight:600;">Miners v1.1.0: NO update needed / Mineurs : aucune MAJ requise.</span></span>
  </div>
</div>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <h1>Blocs Minés</h1>
      <p>Historique des blocs validés avec méthode (PPLNS / SOLO) et preuve scientifique associée</p>
    </div>
    <div class="ch-search-row" style="min-width:300px">
      <input class="ch-input mono" id="bSearch" placeholder="Rechercher par hauteur (#120) ou hash…" onkeydown="if(event.key==='Enter')searchExactBlock()">
      <button class="ch-btn ch-btn-primary" onclick="searchExactBlock()">Ouvrir</button>
    </div>
  </div>

  <div class="ch-kpi-grid">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Total Blocs</div><div class="ch-kpi-val" id="btTotal">—</div><div class="ch-kpi-sub">Depuis #1</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs PPLNS</div><div class="ch-kpi-val c-cyan" id="btPplns">—</div><div class="ch-kpi-sub" id="btPplnsLast">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs SOLO</div><div class="ch-kpi-val c-amber" id="btSolo">—</div><div class="ch-kpi-sub" id="btSoloLast">—</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Récompense Bloc</div><div class="ch-kpi-val c-green">10,00 CURA</div><div class="ch-kpi-sub">LWMA ~60 s</div></div>
  </div>

  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head">
      <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
        <h2 class="ch-card-title">Derniers Blocs</h2>
        <div class="ch-tabs" id="bFilterTabs">
          <button class="ch-tab active" onclick="setBFilter('all',this)">Tous</button>
          <button class="ch-tab" onclick="setBFilter('pplns',this)">PPLNS</button>
          <button class="ch-tab" onclick="setBFilter('solo',this)">SOLO</button>
        </div>
      </div>
      <span class="small muted">Clique sur un bloc pour voir sa fiche complète &amp; sa Preuve Scientifique</span>
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead>
          <tr><th>Hauteur</th><th>Hash</th><th>Date</th><th>Mineur</th><th>Méthode</th><th>Récompense</th><th>Cible / Molécule</th><th>Affinité</th></tr>
        </thead>
        <tbody id="bBody"><tr><td colspan="8" class="muted">Loading…</td></tr></tbody>
      </table>
    </div>
    <div class="ch-pagination">
      <span class="small muted" id="bPageInfo">—</span>
      <div style="display:flex;gap:8px">
        <button class="ch-btn ch-btn-sm" id="bPrev" onclick="chgPage(-1)">← Précédent</button>
        <button class="ch-btn ch-btn-sm" id="bNext" onclick="chgPage(1)">Suivant →</button>
      </div>
    </div>
  </section>
</main>

<div class="ch-modal-bg" id="blkModal" onclick="if(event.target===this)closeModal()">
  <div class="ch-modal">
    <div class="ch-card-head">
      <h2 class="ch-card-title" id="mTitle">Bloc #—</h2>
      <button class="ch-btn ch-btn-sm" onclick="closeModal()">Fermer ✕</button>
    </div>
    <div class="ch-kv-grid" id="mBlockKv"></div>
    <div style="margin-top:18px;padding-top:14px;border-top:1px solid var(--border)">
      <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:10px">
        <h3 id="mSciTitle" class="ch-card-title c-purple">Scientific Proof (MolHash-V3)</h3>
        <a class="ch-btn ch-btn-teal ch-btn-sm" href="/api/discoveries.csv">Exporter CSV</a>
      </div>
      <div class="ch-kv-grid" id="mSciKv"></div>
    </div>
  </div>
</div>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <div class="ch-brand" style="margin-bottom:10px"><img src="/logo.svg" alt="CuraHash"><span>CuraHash</span></div>
      <p class="small muted" style="margin:0;max-width:340px">
        CuraHash — Decentralized Computing for Scientific Discovery. Proof-of-Useful-Work blockchain transforming distributed GPU power into deterministic, verifiable molecular docking research.
      </p>
    </div>
    <div>
      <h4>Infrastructure</h4>
      <ul>
        <li><a href="/pool">Mining Pool (PPLNS &amp; SOLO)</a></li>
        <li><a href="/blocks">Blocs Minés</a></li>
        <li><a href="/explorer">Explorateur Blockchain</a></li>
        <li><a href="/wallet">Web Wallet Non-Custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Scientific Research Explorer</a></li>
        <li><a href="/api/certified.sdf">Export Multi-SDF 3D</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR JSON</a></li>
        <li><a href="/api/info">API Publique (/api/info)</a></li>
      </ul>
    </div>
    <div>
      <h4>Communauté &amp; Contact</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub &amp; Documentation</a></li>
        <li><a href="https://github.com/Curahash/curahash/releases" target="_blank" rel="noopener">Téléchargements Binaires</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord Officiel</a></li>
        <li><a href="#contact" onclick="openChContact(event)">Contact &amp; Support</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Open-Source Protocol · MolHash-V3 + AutoDock Vina 1.2.7 + RDKit</span>
    <span class="mono">In-silico computational research · Not clinically validated medicines</span>
  </div>
</footer>
<div id="chContactModal" style="display:none;position:fixed;inset:0;z-index:9999;background:rgba(2,6,23,.78);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;" onclick="if(event.target===this)closeChContact()">
  <div style="background:#0f172a;border:1px solid rgba(56,189,248,.35);border-radius:16px;max-width:480px;width:100%;padding:24px;color:#e2e8f0;box-shadow:0 24px 60px rgba(0,0,0,.6);">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:19px;color:#f8fafc;">Contact CuraHash</h3>
      <button type="button" onclick="closeChContact()" style="background:none;border:none;color:#94a3b8;font-size:22px;cursor:pointer;line-height:1;">&times;</button>
    </div>
    <p style="margin:0 0 14px;font-size:13px;color:#94a3b8;">Laboratoire, chercheur, mineur, opérateur de nœud ou partenaire ? Votre message arrive directement dans notre boîte privée CuraHash.</p>
    <form id="chContactForm" onsubmit="submitChContact(event)" style="display:flex;flex-direction:column;gap:10px;">
      <input type="text" id="chCName" required maxlength="100" placeholder="Votre nom / Name" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="email" id="chCEmail" required maxlength="150" placeholder="Votre email / Your email" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="text" id="chCOrg" maxlength="120" placeholder="Laboratoire / Organisation (optionnel)" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <select id="chCSubject" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
        <option value="Lab / Academic Collaboration">Laboratoire / Recherche scientifique</option>
        <option value="Mining / Node Support">Minage / Opérateur de nœud</option>
        <option value="Exchange / Partnership">Exchange / Partenariat</option>
        <option value="Bug / Security">Bug / Sécurité</option>
        <option value="Other">Autre / Other</option>
      </select>
      <input type="text" id="chCHp" autocomplete="off" tabindex="-1" style="display:none;" aria-hidden="true">
      <textarea id="chCMsg" required rows="4" maxlength="3000" placeholder="Votre message..." style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;resize:vertical;"></textarea>
      <div id="chCStatus" style="font-size:13px;min-height:18px;"></div>
      <button type="submit" id="chCBtn" style="background:linear-gradient(90deg,#06b6d4,#10b981);color:#04111d;font-weight:700;border:none;border-radius:10px;padding:11px 16px;font-size:14px;cursor:pointer;">Envoyer / Send Message</button>
    </form>
  </div>
</div>
<script>
function openChContact(e){if(e)e.preventDefault();var m=document.getElementById('chContactModal');if(m)m.style.display='flex';}
function closeChContact(){var m=document.getElementById('chContactModal');if(m)m.style.display='none';}
async function submitChContact(e){
  e.preventDefault();
  var btn=document.getElementById('chCBtn'), st=document.getElementById('chCStatus');
  btn.disabled=true; st.style.color='#38bdf8'; st.textContent='Envoi en cours...';
  try{
    var r=await fetch('/api/contact',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({
      name:document.getElementById('chCName').value.trim(),
      email:document.getElementById('chCEmail').value.trim(),
      organization:(document.getElementById('chCOrg')?document.getElementById('chCOrg').value.trim():''),
      subject:document.getElementById('chCSubject').value,
      message:document.getElementById('chCMsg').value.trim(),
      website:document.getElementById('chCHp').value
    })});
    var d=await r.json();
    if(r.ok && d.ok){
      st.style.color='#34d399'; st.textContent='Message envoyé avec succès ! Nous vous répondrons rapidement.';
      document.getElementById('chContactForm').reset();
      setTimeout(closeChContact, 1800);
    }else{
      st.style.color='#f87171'; st.textContent=d.error||'Erreur lors de l envoi.';
    }
  }catch(_){st.style.color='#f87171'; st.textContent='Erreur réseau, réessayez.';}
  btn.disabled=false;
}
</script>
<script src="/i18n.js"></script>
<script>
(function(){
  window.chFmtHash = function(h){
    h = Number(h||0);
    if(!isFinite(h) || h<=0) return '0 mol/s';
    if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
    if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
    if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
    return Math.round(h)+' mol/s';
  };
  window.chShort = function(s, a, b){
    if(!s) return '—'; s = String(s);
    a = a||10; b = b||6;
    return s.length <= a+b+3 ? s : s.slice(0,a)+'…'+s.slice(-b);
  };
  window.chAgo = function(ts){
    if(!ts) return '—';
    const d = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
    if(d < 60) return d+'s';
    if(d < 3600) return Math.floor(d/60)+'m '+ (d%60)+'s';
    if(d < 86400) return Math.floor(d/3600)+'h';
    return Math.floor(d/86400)+'j';
  };
  window.chCopy = function(txt, btn){
    navigator.clipboard.writeText(txt).then(function(){
      if(!btn) return;
      const old = btn.textContent; btn.textContent = 'Copié ✓';
      setTimeout(function(){ btn.textContent = old; }, 1400);
    });
  };
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el = document.getElementById('chNavHeight');
    if(el && d && d.height != null) el.textContent = 'Testnet #' + Number(d.height).toLocaleString();
  }).catch(()=>{});

  // 100% Complete Bidirectional FR <-> EN Switcher (instant, zero-freeze, covers static + dynamic + placeholders)
  const CH_FR_TO_EN = {
    // Nav & Footer
    "Accueil":"Home","Minage":"Mining","Blocs":"Blocks","Explorateur":"Explorer","Science":"Science","Wallet":"Wallet",
    "Commencer à miner":"Start Mining","Explorer les Résultats Scientifiques":"Explore Scientific Results",
    "Blocs Minés":"Mined Blocks","Explorateur Blockchain":"Blockchain Explorer","Web Wallet Non-Custodial":"Non-Custodial Web Wallet",
    "Science & Données":"Science & Data","Export Multi-SDF 3D":"Multi-SDF 3D Export","Bundle FAIR JSON":"FAIR JSON Bundle",
    "API Publique (/api/info)":"Public API (/api/info)","Communauté & Contact":"Community & Contact",
    "Discord Officiel":"Official Discord","GitHub & Documentation":"GitHub & Documentation",
    "Téléchargements Binaires":"Binary Downloads","Contact & Support":"Contact & Support",
    // Home (/)
    "Comment fonctionne le Proof-of-Useful-Work CuraHash":"How CuraHash Proof-of-Useful-Work Works",
    "Puissance de calcul distribuée":"Distributed Computing Power",
    "Les mineurs GPU et CPU rejoignent le réseau en mode SOLO ou PPLNS directement sur n'importe quel nœud complet, sans infrastructure centralisée.":"GPU and CPU miners join the network in SOLO or PPLNS mode directly on any full node, without centralized pool infrastructure.",
    "Docking moléculaire déterministe":"Deterministic Molecular Docking",
    "Chaque hash évalue des ligands contre 10 cibles biologiques PDB réelles (MolHash-V3), puis les meilleurs candidats sont recertifiés en 3D par AutoDock Vina 1.2.7 et RDKit.":"Every hash evaluates ligands against 10 real RCSB PDB biological targets (MolHash-V3), then top candidates are independently recertified in 3D by AutoDock Vina 1.2.7 and RDKit.",
    "Résultats ouverts et vérifiables":"Open & Verifiable Results",
    "Les molécules candidates, scores d'affinité, filtres médicinaux (PAINS, Brenk, Lipinski) et structures 3D (.SDF / FAIR JSON) sont publiés librement pour la recherche.":"Candidate molecules, binding affinity scores, medicinal chemistry filters (PAINS, Brenk, Lipinski) and 3D structures (.SDF / FAIR JSON) are openly published for research.",
    "Derniers Blocs Validés":"Latest Validated Blocks","Tous les blocs →":"All blocks →",
    "Candidats Moléculaires 3D (Vina 1.2.7)":"3D Molecular Candidates (Vina 1.2.7)","Ouvrir en 3D →":"Open in 3D →",
    "Explorateur 3D →":"3D Explorer →","10 CURA / bloc":"10 CURA / block","Rigs GPU / CPU":"GPU / CPU Rigs",
    "Chargement de la structure 3D certifiée…":"Loading certified 3D structure…",
    "Mineur / Pool":"Miner / Pool","Cible":"Target","Affinité":"Affinity","Âge":"Age","Cible PDB":"PDB Target",
    "Famille":"Family","Score Vina":"Vina Score","Statut":"Status","Certifiée":"Certified","Analysée":"Analyzed",
    // Pool (/pool)
    "Nœud complet & pool intégrée · PPLNS (frais 2 % Pot de Listing) & SOLO simultané · Sans serveur central":"Full node & built-in pool · Simultaneous PPLNS (2% Listing Treasury fee) & SOLO · Zero central server",
    "Mes Stats":"My Stats","Hashrate Réseau":"Network Hashrate","Hashrate Pool":"Pool Hashrate",
    "Mineurs / Workers":"Miners / Workers","Connectés en direct":"Connected live","Difficulté Réseau":"Network Difficulty",
    "Blocs PPLNS":"PPLNS Blocks","Blocs SOLO":"SOLO Blocks","Récompense / Temps":"Reward / Block Time",
    "Cible ~60 s":"Target ~60 s","Pot de Listing (2 %)":"Listing Treasury (2%)",
    "Fin du Testnet & Mainnet :":"Testnet End & Mainnet:",
    "20 000 blocs ou 27 janvier 2027 · 1 % Mainnet (210 000 CURA) distribués au prorata · Snapshot annoncé 72 h avant":"20,000 blocks or January 27, 2027 · 1% Mainnet (210,000 CURA) distributed pro-rata · Snapshot announced 72h in advance",
    "Évolution du Hashrate":"Hashrate Evolution","Données réelles":"Real live data","Difficulté":"Difficulty","7J":"7D",
    "Production de Blocs (PPLNS vs SOLO)":"Block Production (PPLNS vs SOLO)","25 derniers blocs · Intervalles & mode":"Last 25 blocks · Intervals & mode",
    "Minage PPLNS (Recommandé)":"PPLNS Mining (Recommended)","Fenêtre 500 shares · Frais 2 %":"500-share window · 2% fee",
    "Paiements proportionnels directs dans la coinbase de chaque bloc PPLNS trouvé.":"Direct proportional payouts in the coinbase of every PPLNS block found.",
    "Minage SOLO Direct":"Direct SOLO Mining","100 % du bloc · 0 % frais":"100% of block · 0% fee",
    "Info Réseau :":"Network Notice:",
    "le minage":"SOLO mining","va prochainement passer":"will soon transition to","en local sur votre propre PC":"local mode on your own PC",
    "(via votre propre":"(via your own","connecté en P2P) afin de renforcer et décentraliser le réseau CuraHash.":"connected over P2P) to strengthen and decentralize the CuraHash network.",
    "Minez en SOLO directement sur votre nœud local (":"Mine SOLO directly on your local node (",
    "Binaires officiels (Linux x86_64 CUDA/OpenCL/CPU) :":"Official binaries (Linux x86_64 CUDA/OpenCL/CPU):",
    "· Port P2P":"· P2P Port","Télécharger cura-miner (.tar.gz)":"Download cura-miner (.tar.gz)","Télécharger cura-node (GitHub) ↗":"Download cura-node (GitHub) ↗",
    "Workers Connectés":"Connected Workers","Worker ↕":"Worker ↕","Adresse ↕":"Address ↕","Mode":"Mode",
    "Hashrate ↕":"Hashrate ↕","Diff Share":"Share Diff","Shares OK / Rej ↕":"Shares OK / Rej ↕","Dernière activité":"Last seen",
    "Réseau (SOLO)":"Network (SOLO)","À jour":"Up to date","⚠ MAJ requise":"⚠ Update needed",
    "Historique des Blocs & Récompenses":"Block & Reward History","Bloc":"Block","Mineur":"Miner","Récompense":"Reward",
    "Copier":"Copy","Aucun worker actif.":"No active workers.","Collecte des mesures réelles en cours…":"Collecting live measurements…",
    "Collecte de la difficulté…":"Collecting difficulty data…",
    // Miner (/miner)
    "Statistiques Mineur":"Miner Statistics","Saisis ton adresse cura1… ci-dessous":"Enter your cura1… address below",
    "Afficher":"Show","⚠ Mise à jour du mineur recommandée":"⚠ Miner update recommended",
    "Un de vos workers a un taux de shares rejetés élevé (ancienne version de":"One of your workers has a high rejected share rate (outdated version of",
    "). Téléchargez la dernière archive (":"). Download the latest archive (",
    ") pour passer à":") to reach","0 % de rejet":"0% rejects","Télécharger la MAJ (.tar.gz)":"Download Update (.tar.gz)",
    "Solde Confirmé":"Confirmed Balance","Part Testnet —":"Testnet Share —","Hashrate Personnel":"Personal Hashrate",
    "Part PPLNS (500)":"PPLNS Share (500)","Est. / bloc PPLNS":"Est. / PPLNS block","Shares Acceptés":"Accepted Shares",
    "Mes Workers":"My Workers","← Retour à la Pool":"← Back to Pool","Shares OK / Rej":"Shares OK / Rej","Dernier vu":"Last seen",
    "En ligne":"Online","Hors ligne":"Offline","Paiements & Blocs Récents":"Recent Payouts & Blocks",
    "Type":"Type","Montant":"Amount","Date":"Date","En attente d'une adresse…":"Waiting for an address…",
    "Aucun worker enregistré pour cette adresse.":"No workers recorded for this address.",
    "Aucun paiement récent enregistré.":"No recent payouts recorded.",
    // Blocks & Explorer
    "Historique des blocs validés avec méthode (PPLNS / SOLO) et preuve scientifique associée":"History of validated blocks with method (PPLNS / SOLO) and associated scientific proof",
    "Rechercher":"Search","Total Blocs":"Total Blocks","Depuis #1":"Since #1","Récompense Bloc":"Block Reward",
    "Tous":"All","Clique sur un bloc pour voir sa fiche complète & sa Preuve Scientifique":"Click any block to inspect its full record & Scientific Proof",
    "Hauteur":"Height","Hash":"Hash","Méthode":"Method","← Précédent":"← Prev","Suivant →":"Next →","Précédent":"Prev",
    "Fermer ✕":"Close ✕","Exporter CSV":"Export CSV","Hash complet":"Full Hash","Bloc précédent":"Previous Block",
    "Transactions":"Transactions","Formule / Ligand":"Formula / Ligand","Score d'affinité":"Affinity Score",
    "Algorithme":"Algorithm","MolHash-V3 (68.7B) · déterministe bit-à-bit":"MolHash-V3 (68.7B) · bit-exact deterministic",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer",
    "Recherche instantanée par adresse (":"Instant lookup by address (",
    "), hash de transaction, hash de bloc ou hauteur":"), transaction hash, block hash, or height",
    "Hauteur de Chaîne":"Chain Height","Blocs confirmés":"Confirmed blocks","En attente":"Pending",
    "Derniers Blocs":"Latest Blocks","Vue complète →":"Full view →","Activité & Transactions Récentes":"Recent Activity & Transactions",
    "Adresse":"Address","Ouvrir":"Open","Aucune transaction.":"No transactions.","Fiche Adresse":"Address Record",
    "Stats Mineur →":"Miner Stats →","Fiche Transaction":"Transaction Record","Expéditeur":"Sender","Destinataire":"Recipient",
    "Frais":"Fee","Statut / Bloc":"Status / Block","Bloc introuvable.":"Block not found.","Transaction introuvable.":"Transaction not found.",
    // Science (/science)
    "Criblage déterministe MolHash-V3 · Recertification 3D AutoDock Vina 1.2.7 + filtres médicinaux RDKit (PAINS, Brenk, Lipinski, Veber)":"Deterministic MolHash-V3 screening · AutoDock Vina 1.2.7 3D recertification + RDKit medicinal filters (PAINS, Brenk, Lipinski, Veber)",
    "Export CSV":"Export CSV","Cadre Méthodologique & Transparence":"Methodological Framework & Transparency",
    "Les scores AutoDock Vina 1.2.7 et les métriques de criblage sont des":"AutoDock Vina 1.2.7 scores and screening metrics are",
    "prédictions informatiques":"computational predictions",
    "de priorisation de candidats ; ils ne prouvent pas une efficacité clinique et nécessitent des validations expérimentales en laboratoire (":"for candidate prioritization; they do not prove clinical efficacy and require experimental laboratory validation (",
    "Cibles PDB":"PDB Targets","Certifiées Vina":"Vina Certified","Analysées 3D":"3D Analyzed",
    "Blocs Scientifiques":"Scientific Blocks","Candidats on-chain":"On-chain candidates","Meilleur Score Vina":"Best Vina Score",
    "Plus négatif = plus fort":"More negative = stronger",
    "Sélectionne une molécule dans le catalogue ci-dessous pour inspecter sa structure 3D (.SDF)":"Select any molecule in the catalog below to inspect its 3D structure (.SDF)",
    "Visualiseur 3D WebGL (3Dmol.js · Protéine PDB + Ligand)":"WebGL 3D Viewer (3Dmol.js · PDB Protein + Ligand)",
    "Protéine PDB: OFF":"PDB Protein: OFF","Protéine PDB: ON":"PDB Protein: ON","Rotation":"Spin",
    "Détails & Contexte de Docking":"Docking Details & Context","Clique sur une ligne du catalogue":"Click a row in the catalog",
    "Citation BibTeX :":"BibTeX Citation:","Catalogue Moléculaire (Clique sur une ligne pour la voir en 3D)":"Molecular Catalog (Click any row to inspect in 3D)",
    "Toutes":"All","Certifiées uniquement":"Certified only","Famille & SMILES":"Family & SMILES",
    "Filtres Médicinaux":"Medicinal Filters","Exports":"Exports","Voir 3D":"View 3D",
    "10 Cibles Thérapeutiques PDB":"10 Therapeutic PDB Targets","Rotation déterministe sur chaque bloc CuraHash":"Deterministic rotation on every CuraHash block",
    "Scientific Evidence — Méthodologie, Cibles PDB & Reproductibilité":"Scientific Evidence — Methodology, PDB Targets & Reproducibility",
    "PROTOCOLE & LOGICIELS":"PROTOCOL & SOFTWARE","Pipeline déterministe vérifiable":"Verifiable Deterministic Pipeline",
    "1. Criblage déterministe":"1. Deterministic screening","MolHash-V3 (68,7 Md combinaisons)":"MolHash-V3 (68.7B combinations)",
    "lié au consensus PoUW.":"bound to PoUW consensus.","2. Conformères 3D & filtres médicinaux":"2. 3D conformers & medicinal filters",
    "3. Recertification 3D indépendante par":"3. Independent 3D recertification with",
    "sur les structures cristallographiques RCSB PDB officielles.":"against official RCSB PDB crystal structures.",
    "VALIDATION STATISTIQUE & LIMITES":"STATISTICAL VALIDATION & LIMITS","Contexte ChEMBL & contrôle négatif":"ChEMBL Context & Negative Control",
    "Les benchmarks internes contre des composés actifs ChEMBL et leurres physico-chimiques (":"Internal benchmarks against ChEMBL active compounds and physicochemical decoys (",
    ") servent uniquement à calibrer la fonction de score. Un":") are used solely to calibrate the scoring function. A",
    "ROC-AUC élevé sur un petit échantillon ciblé":"high ROC-AUC on a small targeted calibration set",
    "reflète une séparation sur ce jeu de calibration,":"reflects separation on that calibration set,",
    "pas une généralisation universelle ni une preuve clinique":"not universal generalization or clinical proof",
    ". Toute molécule candidate reste un résultat":". Every candidate molecule remains an",
    "devant être synthétisé et testé en laboratoire (":"requiring chemical synthesis and laboratory testing (",
    "Structure Cristallographique (RCSB PDB)":"Crystal Structure (RCSB PDB)","Fichier 3D Local":"Local 3D File","Source Officielle":"Official Source",
    "Ribosome 50S / cible antibactérienne":"50S Ribosome / antibacterial target",
    "Protéase NS2B-NS3 (Flavivirus / Dengue)":"NS2B-NS3 Protease (Flavivirus / Dengue)",
    "Enzyme cible antimicrobienne (RCSB 3IUT)":"Antimicrobial target enzyme (RCSB 3IUT)",
    "Cible bactérienne à haute priorité (RCSB 3QGT)":"High-priority bacterial target (RCSB 3QGT)",
    "Cible enzymatique pathogène (RCSB 3UE3)":"Pathogen enzymatic target (RCSB 3UE3)",
    "Cible structurale validée (RCSB 3UHM)":"Validated structural target (RCSB 3UHM)",
    "Cible protéique antibactérienne (RCSB 4K4O)":"Antibacterial protein target (RCSB 4K4O)",
    "(Tuberculose)":"(Tuberculosis)",
    "Cible protéique validée (RCSB 5E1L)":"Validated protein target (RCSB 5E1L)",
    "Protéase principale Mpro (SARS-CoV-2)":"Main Protease Mpro (SARS-CoV-2)",
    "Propriétés":"Properties","Filtres RDKit":"RDKit Filters","Logiciels":"Software","Données 3D":"3D Data",".PDB Protéine":".PDB Protein",
    "Meilleure affinité":"Best affinity","Candidats":"Candidates","Score Vina 1.2.7":"Vina 1.2.7 Score"
  };
  const CH_EN_TO_FR = {
    "Turning Computing Power Into Scientific Discovery.":"Transformer la Puissance de Calcul en Découverte Scientifique.",
    "CuraHash is a decentralized scientific computing network transforming distributed GPU power into verifiable molecular research.":"CuraHash est un réseau de calcul scientifique décentralisé qui transforme la puissance GPU distribuée en recherche moléculaire vérifiable.",
    "Start Mining":"Commencer à miner","Explore Scientific Results":"Explorer les Résultats Scientifiques",
    "Network Hashrate":"Hashrate Réseau","Active Miners":"Mineurs Actifs","Active Workers":"Workers Actifs",
    "Blocks Mined":"Blocs Minés","Docking Certified":"Docking Certifié","Total Rewards":"Récompenses Totales",
    "Mining Operations Dashboard":"Tableau de Bord Opérations Minage",
    "Scientific Research Explorer":"Explorateur de Recherche Scientifique",
    "In-silico computational research · Not clinically validated medicines":"Recherche informatique in silico · Ne constitue pas un médicament validé cliniquement",
    "Loading…":"Chargement…","No data":"Aucune donnée"
  };
  const CH_PH_EN = {
    "Filtrer adresse ou worker…":"Filter address or worker…",
    "Suivre mon adresse cura1… (page dédiée)":"Track my cura1… address (dedicated page)",
    "Adresse cura1..., hash TX, hash de bloc ou hauteur (ex: 120)…":"cura1... address, TX hash, block hash, or height (e.g. 120)…",
    "Filtrer PDB, famille ou SMILES…":"Filter PDB, family, or SMILES…",
    "Rechercher par hauteur (#120) ou hash…":"Search by height (#120) or hash…"
  };
  function chTranslateDynamic(txt, lang){
    if(lang === 'en'){
      return txt
        .replace(/Bloc #/g, 'Block #')
        .replace(/Dernier #/g, 'Latest #')
        .replace(/ shares acceptés/g, ' shares accepted')
        .replace(/ nœuds P2P/g, ' P2P nodes')
        .replace(/Moy\. (\d+) s \/ bloc/g, 'Avg. $1 s / block')
        .replace(/il y a (\d+ [smhj])/g, '$1 ago')
        .replace(/Rejets : /g, 'Rejected: ')
        .replace(/ en ligne \/ (\d+) worker\(s\)/g, ' online / $1 worker(s)')
        .replace(/Part Mainnet ≈ /g, 'Mainnet Share ≈ ')
        .replace(/Part Testnet au prorata/g, 'Pro-rata Testnet share')
        .replace(/\/ 20 000 blocs/g, '/ 20,000 blocks')
        .replace(/ points réels · Pic /g, ' real points · Peak ')
        .replace(/Évolution Difficulté LWMA \(/g, 'LWMA Difficulty Evolution (')
        .replace(/ blocs · Pic /g, ' blocks · Peak ')
        .replace(/\/ bloc PPLNS/g, '/ PPLNS block');
    }
    return txt;
  }
  const CH_ORIG = new WeakMap();
  const CH_LAST = new WeakMap();
  const CH_PH_ORIG = new WeakMap();
  function applyChLang(lang){
    document.documentElement.lang = lang;
    localStorage.setItem('cura_lang', lang);
    document.querySelectorAll('.ch-lang-btn').forEach(b=> b.classList.toggle('active', b.getAttribute('data-lang')===lang));
    const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    let n;
    while((n = w.nextNode())){
      if(!n.parentElement || /^(SCRIPT|STYLE|TEXTAREA|INPUT)$/.test(n.parentElement.tagName)) continue;
      const cur = n.nodeValue;
      if(!CH_ORIG.has(n) || (CH_LAST.has(n) && cur !== CH_LAST.get(n))) CH_ORIG.set(n, cur);
      const orig = CH_ORIG.get(n);
      const trimmed = orig.trim();
      let target;
      if(lang === 'fr'){
        const mapped = CH_EN_TO_FR[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : orig;
      } else {
        const mapped = CH_FR_TO_EN[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : chTranslateDynamic(orig, 'en');
      }
      if(n.nodeValue !== target) n.nodeValue = target;
      CH_LAST.set(n, target);
    }
    document.querySelectorAll('input[placeholder]').forEach(inp=>{
      if(!CH_PH_ORIG.has(inp)) CH_PH_ORIG.set(inp, inp.placeholder);
      const orig = CH_PH_ORIG.get(inp);
      inp.placeholder = lang === 'en' ? (CH_PH_EN[orig] || orig) : orig;
    });
  }
  window.__chSetLang = applyChLang;
  const initLang = localStorage.getItem('cura_lang') || 'fr';
  setTimeout(()=>applyChLang(initLang), 100);
  setInterval(()=>{
    const l = localStorage.getItem('cura_lang') || 'fr';
    if(l === 'en') applyChLang('en');
  }, 2500);

  // Zero-dependency, 100% CSP-safe interactive 3D MOL/SDF Molecular Renderer (real 3D X/Y/Z atoms + bonds)
  window.chMol3D = function(container, sdfText, opts){
    opts = opts || {};
    const lines = String(sdfText||'').split(String.fromCharCode(10));
    if(lines.length < 5) return null;
    const counts = lines[3] || '';
    const nAtoms = parseInt(counts.slice(0,3).trim(), 10) || 0;
    const nBonds = parseInt(counts.slice(3,6).trim(), 10) || 0;
    if(!nAtoms) return null;
    const rawAtoms = [], rawBonds = [], countsEl = {};
    for(let i=0;i<nAtoms;i++){
      const L = lines[4+i] || '';
      const x = parseFloat(L.slice(0,10)), y = parseFloat(L.slice(10,20)), z = parseFloat(L.slice(20,30));
      const el = (L.slice(31,34).trim() || 'C').toUpperCase();
      if(!isFinite(x)) continue;
      countsEl[el] = (countsEl[el]||0) + 1;
      rawAtoms.push({x,y,z,el});
    }
    if(!rawAtoms.length) return null;
    for(let i=0;i<nBonds;i++){
      const L = lines[4+nAtoms+i] || '';
      const a = (parseInt(L.slice(0,3).trim(),10)||0)-1;
      const b = (parseInt(L.slice(3,6).trim(),10)||0)-1;
      const ord = parseInt(L.slice(6,9).trim(),10)||1;
      if(a>=0 && b>=0 && a<rawAtoms.length && b<rawAtoms.length) rawBonds.push({a,b,ord});
    }
    // Hide hydrogens by default (standard medicinal chemistry 3D view: PyMOL/ChimeraX) so each scaffold's rings & heteroatoms stand out clearly
    const mapIdx = new Array(rawAtoms.length).fill(-1);
    const atoms = [], bonds = [];
    let cx=0, cy=0, cz=0;
    rawAtoms.forEach((a,idx)=>{
      if(a.el === 'H') return;
      mapIdx[idx] = atoms.length;
      atoms.push({x:a.x, y:a.y, z:a.z, el:a.el});
      cx+=a.x; cy+=a.y; cz+=a.z;
    });
    if(!atoms.length) return null;
    cx/=atoms.length; cy/=atoms.length; cz/=atoms.length;
    let maxR = 1;
    atoms.forEach(a=>{ a.x-=cx; a.y-=cy; a.z-=cz; const r=Math.hypot(a.x,a.y,a.z); if(r>maxR) maxR=r; });
    rawBonds.forEach(b=>{
      const na = mapIdx[b.a], nb = mapIdx[b.b];
      if(na>=0 && nb>=0) bonds.push({a:na, b:nb, ord:b.ord});
    });
    const orderEl = ['C','H','N','O','F','CL','BR','S','P'];
    const formula = orderEl.filter(e=>countsEl[e]).map(e => (e.length>1?e[0]+e.slice(1).toLowerCase():e) + (countsEl[e]>1?countsEl[e]:'')).join('');
    const hudTxt = `${formula} · ${atoms.length} atomes lourds · ${bonds.length} liaisons (H masqués)`;
    const COL = {C:'#35D9E8', N:'#3185FF', O:'#EF4444', S:'#F59E0B', F:'#32D583', CL:'#32D583', BR:'#A78BFA', P:'#F97316', H:'#94A3B8'};
    const RAD = {C:0.42, N:0.40, O:0.39, S:0.48, F:0.36, CL:0.46, H:0.24};
    container.innerHTML = '';
    const cv = document.createElement('canvas');
    cv.style.cssText = 'width:100%;height:100%;display:block;cursor:grab';
    container.appendChild(cv);
    const ctx = cv.getContext('2d');
    let rx = 0.35, ry = 0.4, zoom = 1.0, spin = opts.spin !== false, style = opts.style || 'stick';
    let drag = false, lx = 0, ly = 0, raf = 0;

    cv.onpointerdown = e => { drag = true; lx = e.clientX; ly = e.clientY; cv.style.cursor='grabbing'; cv.setPointerCapture(e.pointerId); };
    cv.onpointerup = () => { drag = false; cv.style.cursor='grab'; };
    cv.onpointermove = e => { if(!drag) return; ry += (e.clientX-lx)*0.01; rx += (e.clientY-ly)*0.01; lx=e.clientX; ly=e.clientY; };
    cv.onwheel = e => { e.preventDefault(); zoom = Math.max(0.55, Math.min(2.2, zoom * (e.deltaY>0 ? 0.92 : 1.08))); };

    function frame(){
      const dpr = window.devicePixelRatio || 1;
      const w = container.clientWidth || 420, h = container.clientHeight || 340;
      if(cv.width !== Math.round(w*dpr) || cv.height !== Math.round(h*dpr)){ cv.width = Math.round(w*dpr); cv.height = Math.round(h*dpr); }
      ctx.setTransform(dpr,0,0,dpr,0,0);
      const bg = ctx.createRadialGradient(w*0.5,h*0.45,10,w*0.5,h*0.5,Math.max(w,h)*0.65);
      bg.addColorStop(0,'#122238'); bg.addColorStop(1,'#080D18');
      ctx.fillStyle = bg; ctx.fillRect(0,0,w,h);

      if(spin && !drag) ry += 0.008;
      const sx = Math.sin(rx), cxr = Math.cos(rx), sy = Math.sin(ry), cyr = Math.cos(ry);
      const scale = (Math.min(w,h) * 0.37 / maxR) * zoom;
      const proj = atoms.map(a=>{
        const x1 = a.x*cyr + a.z*sy, z1 = -a.x*sy + a.z*cyr;
        const y2 = a.y*cxr - z1*sx, z2 = a.y*sx + z1*cxr;
        const p = 1 / (1 - z2/(maxR*4.5));
        return {x: w/2 + x1*scale*p, y: h/2 - y2*scale*p, z: z2, p, el: a.el};
      });

      const items = [];
      bonds.forEach(b=> items.push({t:'b', z:(proj[b.a].z+proj[b.b].z)/2, b}));
      proj.forEach((p,i)=> items.push({t:'a', z:p.z, p, i}));
      items.sort((u,v)=> u.z - v.z);

      items.forEach(it=>{
        if(it.t==='b'){
          const p1 = proj[it.b.a], p2 = proj[it.b.b];
          const dx = p2.x-p1.x, dy = p2.y-p1.y, len = Math.hypot(dx,dy)||1;
          const nx = -dy/len*2.3, ny = dx/len*2.3;
          ctx.strokeStyle = style==='surface' ? 'rgba(139,155,178,0.45)' : 'rgba(148,163,184,0.72)';
          ctx.lineWidth = Math.max(1.5, 2.8 * ((p1.p+p2.p)/2));
          ctx.lineCap = 'round';
          if(it.b.ord === 2){
            ctx.beginPath(); ctx.moveTo(p1.x+nx,p1.y+ny); ctx.lineTo(p2.x+nx,p2.y+ny); ctx.stroke();
            ctx.beginPath(); ctx.moveTo(p1.x-nx,p1.y-ny); ctx.lineTo(p2.x-nx,p2.y-ny); ctx.stroke();
          } else {
            ctx.beginPath(); ctx.moveTo(p1.x,p1.y); ctx.lineTo(p2.x,p2.y); ctx.stroke();
          }
        } else {
          const p = it.p, col = COL[p.el] || '#35D9E8';
          const baseR = (RAD[p.el] || 0.4) * scale * p.p * (style==='surface' ? 1.85 : 0.72);
          if(style==='surface'){
            ctx.fillStyle = col + '26';
            ctx.beginPath(); ctx.arc(p.x, p.y, baseR, 0, Math.PI*2); ctx.fill();
            ctx.strokeStyle = col + '55'; ctx.lineWidth = 1; ctx.stroke();
          } else {
            const g = ctx.createRadialGradient(p.x-baseR*0.32, p.y-baseR*0.32, baseR*0.1, p.x, p.y, baseR);
            g.addColorStop(0, '#FFFFFF'); g.addColorStop(0.28, col); g.addColorStop(1, '#081222');
            ctx.fillStyle = g;
            ctx.beginPath(); ctx.arc(p.x, p.y, Math.max(3, baseR), 0, Math.PI*2); ctx.fill();
            if(p.el !== 'C' && baseR > 5.5){
              ctx.fillStyle = '#FFFFFF';
              ctx.font = '700 ' + Math.round(Math.min(11, baseR*1.1)) + 'px monospace';
              ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
              ctx.fillText(p.el, p.x, p.y + 0.5);
            }
          }
        }
      });
      ctx.fillStyle = 'rgba(139,155,178,0.85)';
      ctx.font = '11px monospace';
      ctx.textAlign = 'left'; ctx.textBaseline = 'top';
      ctx.fillText(hudTxt, 12, 10);
      raf = requestAnimationFrame(frame);
    }
    frame();
    return {
      setStyle: s => { style = s; },
      toggleSpin: () => { spin = !spin; },
      reset: () => { rx = 0.35; ry = 0.4; zoom = 1.0; },
      destroy: () => cancelAnimationFrame(raf)
    };
  };
})();
</script>
<script>
let rawBlocks = [], bFilter = 'all', page = 0;
const PER_PAGE = 15;

function setBFilter(f, btn){
  bFilter = f; page = 0;
  document.querySelectorAll('#bFilterTabs .ch-tab').forEach(b=>b.classList.remove('active'));
  if(btn) btn.classList.add('active');
  renderBlocks();
}
function chgPage(d){ page = Math.max(0, page + d); renderBlocks(); }
function closeModal(){ document.getElementById('blkModal').classList.remove('open'); }

async function openBlockDetail(id){
  try {
    const b = await fetch('/api/block/' + encodeURIComponent(id)).then(r=>r.json());
    if(!b || b.error){ alert('Bloc introuvable'); return; }
    const hdr = b.header || b;
    const h = hdr.height ?? b.height ?? id;
    const isPplns = (b.coinbase_payouts && b.coinbase_payouts.length > 1) || Number(b.payouts||1) > 1;
    document.getElementById('mTitle').innerHTML = `Bloc #${h} ${isPplns?'<span class="ch-badge ch-badge-cyan">PPLNS</span>':'<span class="ch-badge ch-badge-amber">SOLO</span>'}`;
    document.getElementById('mBlockKv').innerHTML = `
      <div class="k">Hash complet</div><div class="v mono">${b.hash || hdr.hash || '—'}</div>
      <div class="k">Bloc précédent</div><div class="v mono">${hdr.prev_hash || b.prev_hash || '—'}</div>
      <div class="k">Date</div><div class="v">${hdr.timestamp ? new Date(hdr.timestamp*1000).toLocaleString() : (b.timestamp ? new Date(b.timestamp*1000).toLocaleString() : '—')}</div>
      <div class="k">Mineur</div><div class="v mono">${b.miner || (b.coinbase_payouts&&b.coinbase_payouts[0]&&b.coinbase_payouts[0].address) || '—'}</div>
      <div class="k">Difficulté</div><div class="v mono">${Number(hdr.difficulty ?? b.difficulty ?? 0).toLocaleString()}</div>
      <div class="k">Récompense</div><div class="v mono c-green">${b.reward_cura ?? '10.00000000 CURA'}</div>
      <div class="k">Transactions</div><div class="v mono">${b.tx_count ?? (b.transactions?b.transactions.length:0)}</div>`;
    const aff = b.affinity_kcal != null ? Number(b.affinity_kcal).toFixed(3)+' kcal/mol' : (hdr.affinity_mkcal != null ? (Number(hdr.affinity_mkcal)/1000).toFixed(3)+' kcal/mol' : '—');
    const algo = b.algorithm || (Number(b.height ?? hdr.height ?? 0) >= 1360 ? 'MolHash-V3 (68.7B)' : 'MolHash-V2 (1.07B)');
    const sciT = document.getElementById('mSciTitle');
    if (sciT) sciT.textContent = 'Scientific Proof (' + algo.split(' ')[0] + ')';
    document.getElementById('mSciKv').innerHTML = `
      <div class="k">Cible PDB</div><div class="v mono">${hdr.target_id || b.target_id || '—'}</div>
      <div class="k">Formule / Ligand</div><div class="v mono">${b.formula || hdr.ligand_hash || '—'}</div>
      <div class="k">Score d'affinité</div><div class="v mono c-purple"><strong>${aff}</strong></div>
      <div class="k">Nonce</div><div class="v mono">${hdr.nonce ?? b.nonce ?? '—'}</div>
      <div class="k">Algorithme</div><div class="v">${algo} · déterministe bit-à-bit</div>`;
    document.getElementById('blkModal').classList.add('open');
  } catch(e){ console.error(e); }
}

function searchExactBlock(){
  const q = (document.getElementById('bSearch').value||'').trim().replace(/^#/,'');
  if(!q) return;
  openBlockDetail(q);
}

function renderBlocks(){
  const rows = rawBlocks.filter(b=>{
    const isPplns = Number(b.payouts||1) > 1;
    if(bFilter==='pplns' && !isPplns) return false;
    if(bFilter==='solo' && isPplns) return false;
    return true;
  });
  const maxP = Math.max(0, Math.ceil(rows.length / PER_PAGE) - 1);
  if(page > maxP) page = maxP;
  const slice = rows.slice(page*PER_PAGE, (page+1)*PER_PAGE);
  document.getElementById('bPageInfo').textContent = `Page ${page+1} / ${maxP+1} (${rows.length} blocs récents affichés)`;
  document.getElementById('bPrev').disabled = page <= 0;
  document.getElementById('bNext').disabled = page >= maxP;
  document.getElementById('bBody').innerHTML = slice.map(b=>{
    const isPplns = Number(b.payouts||1) > 1;
    const mB = isPplns ? '<span class="ch-badge ch-badge-cyan">PPLNS</span>' : '<span class="ch-badge ch-badge-amber">SOLO</span>';
    const dt = b.timestamp ? new Date(b.timestamp*1000).toLocaleTimeString() + ' ('+chAgo(b.timestamp)+')' : '—';
    return `<tr class="clickable" onclick="openBlockDetail(${b.height})">
      <td class="mono"><strong>#${b.height}</strong></td>
      <td class="mono muted">${chShort(b.hash,10,6)}</td>
      <td class="small muted">${dt}</td>
      <td class="mono"><a href="/miner?addr=${encodeURIComponent(b.miner||'')}" onclick="event.stopPropagation()">${chShort(b.miner,10,5)}</a></td>
      <td>${mB}</td>
      <td class="mono c-green">${b.reward_cura!=null?Number(b.reward_cura).toFixed(2)+' CURA':'10.00 CURA'}</td>
      <td class="mono">${b.target_id||'—'} <span class="muted small">${b.formula||''}</span></td>
      <td class="mono c-purple">${b.affinity_kcal!=null?Number(b.affinity_kcal).toFixed(2)+' kcal/mol':'—'}</td>
    </tr>`;
  }).join('') || '<tr><td colspan="8" class="muted">No data</td></tr>';
}

async function loadBlocks(){
  const d = await fetch('/api/blocks').then(r=>r.json());
  rawBlocks = d.blocks || [];
  document.getElementById('btTotal').textContent = Number(d.total_blocks||rawBlocks.length).toLocaleString();
  document.getElementById('btPplns').textContent = Number(d.total_pplns||0).toLocaleString();
  document.getElementById('btPplnsLast').textContent = d.last_pplns ? 'Dernier #'+d.last_pplns.height : '—';
  document.getElementById('btSolo').textContent = Number(d.total_solo||0).toLocaleString();
  document.getElementById('btSoloLast').textContent = d.last_solo ? 'Dernier #'+d.last_solo.height : '—';
  renderBlocks();
}
loadBlocks();
setInterval(loadBlocks, 15000);
const qp = new URLSearchParams(location.search).get('h');
if(qp) openBlockDetail(qp);
</script>
</body>
</html>"###;

const EXPLORER_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Explorateur Blockchain — CuraHash</title>
<link rel="stylesheet" href="/theme.css">
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-brand-tag">Testnet</span>
    </a>
    <div class="ch-links" id="chNavLinks"><a href="/" class="">Accueil</a><a href="/pool" class="">Minage</a><a href="/blocks" class="">Blocs</a><a href="/explorer" class="active">Explorateur</a><a href="/science" class="">Science</a><a href="/research-observatory" class="">Observatory</a><a href="/wallet" class="">Wallet</a><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Docs</a><a href="#contact" onclick="openChContact(event)">Contact</a></div>
    <div class="ch-nav-right">
      <div class="ch-net-pill" id="chNetPill"><span class="ch-dot"></span><span class="mono" id="chNavHeight">Testnet Live</span></div>
      <div class="ch-lang">
        <button class="ch-lang-btn active" data-lang="fr" onclick="window.__chSetLang&&window.__chSetLang('fr')">FR</button>
        <button class="ch-lang-btn" data-lang="en" onclick="window.__chSetLang&&window.__chSetLang('en')">EN</button>
      </div>
      <a class="ch-btn ch-btn-primary ch-nav-cta" href="/pool">Start Mining</a>
      <button class="ch-nav-burger" aria-label="Menu" onclick="document.getElementById('chNavLinks').classList.toggle('open')">&#9776;</button>
    </div>
  </nav>
</header>
<div id="ch-node-update-banner" style="background:linear-gradient(90deg,rgba(245,158,11,.18),rgba(239,68,68,.16),rgba(245,158,11,.18));border-bottom:1px solid rgba(245,158,11,.45);color:#fef3c7;padding:10px 16px;font-size:13px;line-height:1.45;text-align:center;">
  <div style="max-width:1200px;margin:0 auto;display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:8px 14px;">
    <span style="background:#f59e0b;color:#0b1120;font-weight:800;padding:2px 8px;border-radius:999px;font-size:11px;letter-spacing:.04em;">NODE OPERATORS / OPÉRATEURS DE NŒUDS</span>
    <span><strong>Rotation des maladies active (#2120+ · Cancer → Alzheimer → Parkinson → AMR) :</strong> mettez à jour votre nœud (<code style="background:rgba(15,23,42,.7);padding:2px 6px;border-radius:4px;color:#fde68a;">git pull &amp;&amp; cargo build --release --bin cura-node</code>) · <em>Node operators: please rebuild cura-node to stay synced.</em> <span style="color:#86efac;font-weight:600;">Miners v1.1.0: NO update needed / Mineurs : aucune MAJ requise.</span></span>
  </div>
</div>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <h1>Explorateur Blockchain CuraHash</h1>
      <p>Recherche instantanée par adresse (<span class="mono">cura1…</span>), hash de transaction, hash de bloc ou hauteur</p>
    </div>
  </div>

  <section class="ch-card" style="border-color:rgba(49,133,255,.35);padding:16px 18px">
    <div class="ch-search-row">
      <input class="ch-input mono" id="exSearch" placeholder="Adresse cura1..., hash TX, hash de bloc ou hauteur (ex: 120)…" onkeydown="if(event.key==='Enter')runSearch()">
      <button class="ch-btn ch-btn-primary" onclick="runSearch()">Rechercher</button>
    </div>
  </section>

  <section class="ch-card" id="exResult" style="display:none;margin-top:16px;border-color:var(--border-hi)"></section>

  <div class="ch-kpi-grid" style="margin-top:16px">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hauteur de Chaîne</div><div class="ch-kpi-val c-cyan" id="exHeight">—</div><div class="ch-kpi-sub">Blocs confirmés</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Difficulté Réseau</div><div class="ch-kpi-val" id="exDiff">—</div><div class="ch-kpi-sub">LWMA</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Mempool</div><div class="ch-kpi-val c-blue" id="exMempool">0</div><div class="ch-kpi-sub">En attente</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Pot de Listing (2 %)</div><div class="ch-kpi-val c-purple" id="exTreas">—</div><div class="ch-kpi-sub mono small">cura1k4v5…kmg3</div></div>
  </div>

  <div class="ch-grid-2" style="margin-top:16px">
    <section class="ch-card">
      <div class="ch-card-head">
        <h2 class="ch-card-title">Derniers Blocs</h2>
        <a class="small" href="/blocks">Vue complète →</a>
      </div>
      <div class="ch-table-wrap">
        <table class="ch-table">
          <thead><tr><th>Hauteur</th><th>Hash</th><th>Mode</th><th>Cible</th><th>Âge</th></tr></thead>
          <tbody id="exBlocks"><tr><td colspan="5" class="muted">Loading…</td></tr></tbody>
        </table>
      </div>
    </section>

    <section class="ch-card">
      <div class="ch-card-head">
        <h2 class="ch-card-title">Activité &amp; Transactions Récentes</h2>
      </div>
      <div class="ch-table-wrap">
        <table class="ch-table">
          <thead><tr><th>TX / Type</th><th>Destinataire</th><th>Montant</th><th>Bloc</th></tr></thead>
          <tbody id="exTxs"><tr><td colspan="4" class="muted">Loading…</td></tr></tbody>
        </table>
      </div>
    </section>
  </div>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <div class="ch-brand" style="margin-bottom:10px"><img src="/logo.svg" alt="CuraHash"><span>CuraHash</span></div>
      <p class="small muted" style="margin:0;max-width:340px">
        CuraHash — Decentralized Computing for Scientific Discovery. Proof-of-Useful-Work blockchain transforming distributed GPU power into deterministic, verifiable molecular docking research.
      </p>
    </div>
    <div>
      <h4>Infrastructure</h4>
      <ul>
        <li><a href="/pool">Mining Pool (PPLNS &amp; SOLO)</a></li>
        <li><a href="/blocks">Blocs Minés</a></li>
        <li><a href="/explorer">Explorateur Blockchain</a></li>
        <li><a href="/wallet">Web Wallet Non-Custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Scientific Research Explorer</a></li>
        <li><a href="/api/certified.sdf">Export Multi-SDF 3D</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR JSON</a></li>
        <li><a href="/api/info">API Publique (/api/info)</a></li>
      </ul>
    </div>
    <div>
      <h4>Communauté &amp; Contact</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub &amp; Documentation</a></li>
        <li><a href="https://github.com/Curahash/curahash/releases" target="_blank" rel="noopener">Téléchargements Binaires</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord Officiel</a></li>
        <li><a href="#contact" onclick="openChContact(event)">Contact &amp; Support</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Open-Source Protocol · MolHash-V3 + AutoDock Vina 1.2.7 + RDKit</span>
    <span class="mono">In-silico computational research · Not clinically validated medicines</span>
  </div>
</footer>
<div id="chContactModal" style="display:none;position:fixed;inset:0;z-index:9999;background:rgba(2,6,23,.78);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;" onclick="if(event.target===this)closeChContact()">
  <div style="background:#0f172a;border:1px solid rgba(56,189,248,.35);border-radius:16px;max-width:480px;width:100%;padding:24px;color:#e2e8f0;box-shadow:0 24px 60px rgba(0,0,0,.6);">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:19px;color:#f8fafc;">Contact CuraHash</h3>
      <button type="button" onclick="closeChContact()" style="background:none;border:none;color:#94a3b8;font-size:22px;cursor:pointer;line-height:1;">&times;</button>
    </div>
    <p style="margin:0 0 14px;font-size:13px;color:#94a3b8;">Laboratoire, chercheur, mineur, opérateur de nœud ou partenaire ? Votre message arrive directement dans notre boîte privée CuraHash.</p>
    <form id="chContactForm" onsubmit="submitChContact(event)" style="display:flex;flex-direction:column;gap:10px;">
      <input type="text" id="chCName" required maxlength="100" placeholder="Votre nom / Name" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="email" id="chCEmail" required maxlength="150" placeholder="Votre email / Your email" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="text" id="chCOrg" maxlength="120" placeholder="Laboratoire / Organisation (optionnel)" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <select id="chCSubject" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
        <option value="Lab / Academic Collaboration">Laboratoire / Recherche scientifique</option>
        <option value="Mining / Node Support">Minage / Opérateur de nœud</option>
        <option value="Exchange / Partnership">Exchange / Partenariat</option>
        <option value="Bug / Security">Bug / Sécurité</option>
        <option value="Other">Autre / Other</option>
      </select>
      <input type="text" id="chCHp" autocomplete="off" tabindex="-1" style="display:none;" aria-hidden="true">
      <textarea id="chCMsg" required rows="4" maxlength="3000" placeholder="Votre message..." style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;resize:vertical;"></textarea>
      <div id="chCStatus" style="font-size:13px;min-height:18px;"></div>
      <button type="submit" id="chCBtn" style="background:linear-gradient(90deg,#06b6d4,#10b981);color:#04111d;font-weight:700;border:none;border-radius:10px;padding:11px 16px;font-size:14px;cursor:pointer;">Envoyer / Send Message</button>
    </form>
  </div>
</div>
<script>
function openChContact(e){if(e)e.preventDefault();var m=document.getElementById('chContactModal');if(m)m.style.display='flex';}
function closeChContact(){var m=document.getElementById('chContactModal');if(m)m.style.display='none';}
async function submitChContact(e){
  e.preventDefault();
  var btn=document.getElementById('chCBtn'), st=document.getElementById('chCStatus');
  btn.disabled=true; st.style.color='#38bdf8'; st.textContent='Envoi en cours...';
  try{
    var r=await fetch('/api/contact',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({
      name:document.getElementById('chCName').value.trim(),
      email:document.getElementById('chCEmail').value.trim(),
      organization:(document.getElementById('chCOrg')?document.getElementById('chCOrg').value.trim():''),
      subject:document.getElementById('chCSubject').value,
      message:document.getElementById('chCMsg').value.trim(),
      website:document.getElementById('chCHp').value
    })});
    var d=await r.json();
    if(r.ok && d.ok){
      st.style.color='#34d399'; st.textContent='Message envoyé avec succès ! Nous vous répondrons rapidement.';
      document.getElementById('chContactForm').reset();
      setTimeout(closeChContact, 1800);
    }else{
      st.style.color='#f87171'; st.textContent=d.error||'Erreur lors de l envoi.';
    }
  }catch(_){st.style.color='#f87171'; st.textContent='Erreur réseau, réessayez.';}
  btn.disabled=false;
}
</script>
<script src="/i18n.js"></script>
<script>
(function(){
  window.chFmtHash = function(h){
    h = Number(h||0);
    if(!isFinite(h) || h<=0) return '0 mol/s';
    if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
    if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
    if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
    return Math.round(h)+' mol/s';
  };
  window.chShort = function(s, a, b){
    if(!s) return '—'; s = String(s);
    a = a||10; b = b||6;
    return s.length <= a+b+3 ? s : s.slice(0,a)+'…'+s.slice(-b);
  };
  window.chAgo = function(ts){
    if(!ts) return '—';
    const d = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
    if(d < 60) return d+'s';
    if(d < 3600) return Math.floor(d/60)+'m '+ (d%60)+'s';
    if(d < 86400) return Math.floor(d/3600)+'h';
    return Math.floor(d/86400)+'j';
  };
  window.chCopy = function(txt, btn){
    navigator.clipboard.writeText(txt).then(function(){
      if(!btn) return;
      const old = btn.textContent; btn.textContent = 'Copié ✓';
      setTimeout(function(){ btn.textContent = old; }, 1400);
    });
  };
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el = document.getElementById('chNavHeight');
    if(el && d && d.height != null) el.textContent = 'Testnet #' + Number(d.height).toLocaleString();
  }).catch(()=>{});

  // 100% Complete Bidirectional FR <-> EN Switcher (instant, zero-freeze, covers static + dynamic + placeholders)
  const CH_FR_TO_EN = {
    // Nav & Footer
    "Accueil":"Home","Minage":"Mining","Blocs":"Blocks","Explorateur":"Explorer","Science":"Science","Wallet":"Wallet",
    "Commencer à miner":"Start Mining","Explorer les Résultats Scientifiques":"Explore Scientific Results",
    "Blocs Minés":"Mined Blocks","Explorateur Blockchain":"Blockchain Explorer","Web Wallet Non-Custodial":"Non-Custodial Web Wallet",
    "Science & Données":"Science & Data","Export Multi-SDF 3D":"Multi-SDF 3D Export","Bundle FAIR JSON":"FAIR JSON Bundle",
    "API Publique (/api/info)":"Public API (/api/info)","Communauté & Contact":"Community & Contact",
    "Discord Officiel":"Official Discord","GitHub & Documentation":"GitHub & Documentation",
    "Téléchargements Binaires":"Binary Downloads","Contact & Support":"Contact & Support",
    // Home (/)
    "Comment fonctionne le Proof-of-Useful-Work CuraHash":"How CuraHash Proof-of-Useful-Work Works",
    "Puissance de calcul distribuée":"Distributed Computing Power",
    "Les mineurs GPU et CPU rejoignent le réseau en mode SOLO ou PPLNS directement sur n'importe quel nœud complet, sans infrastructure centralisée.":"GPU and CPU miners join the network in SOLO or PPLNS mode directly on any full node, without centralized pool infrastructure.",
    "Docking moléculaire déterministe":"Deterministic Molecular Docking",
    "Chaque hash évalue des ligands contre 10 cibles biologiques PDB réelles (MolHash-V3), puis les meilleurs candidats sont recertifiés en 3D par AutoDock Vina 1.2.7 et RDKit.":"Every hash evaluates ligands against 10 real RCSB PDB biological targets (MolHash-V3), then top candidates are independently recertified in 3D by AutoDock Vina 1.2.7 and RDKit.",
    "Résultats ouverts et vérifiables":"Open & Verifiable Results",
    "Les molécules candidates, scores d'affinité, filtres médicinaux (PAINS, Brenk, Lipinski) et structures 3D (.SDF / FAIR JSON) sont publiés librement pour la recherche.":"Candidate molecules, binding affinity scores, medicinal chemistry filters (PAINS, Brenk, Lipinski) and 3D structures (.SDF / FAIR JSON) are openly published for research.",
    "Derniers Blocs Validés":"Latest Validated Blocks","Tous les blocs →":"All blocks →",
    "Candidats Moléculaires 3D (Vina 1.2.7)":"3D Molecular Candidates (Vina 1.2.7)","Ouvrir en 3D →":"Open in 3D →",
    "Explorateur 3D →":"3D Explorer →","10 CURA / bloc":"10 CURA / block","Rigs GPU / CPU":"GPU / CPU Rigs",
    "Chargement de la structure 3D certifiée…":"Loading certified 3D structure…",
    "Mineur / Pool":"Miner / Pool","Cible":"Target","Affinité":"Affinity","Âge":"Age","Cible PDB":"PDB Target",
    "Famille":"Family","Score Vina":"Vina Score","Statut":"Status","Certifiée":"Certified","Analysée":"Analyzed",
    // Pool (/pool)
    "Nœud complet & pool intégrée · PPLNS (frais 2 % Pot de Listing) & SOLO simultané · Sans serveur central":"Full node & built-in pool · Simultaneous PPLNS (2% Listing Treasury fee) & SOLO · Zero central server",
    "Mes Stats":"My Stats","Hashrate Réseau":"Network Hashrate","Hashrate Pool":"Pool Hashrate",
    "Mineurs / Workers":"Miners / Workers","Connectés en direct":"Connected live","Difficulté Réseau":"Network Difficulty",
    "Blocs PPLNS":"PPLNS Blocks","Blocs SOLO":"SOLO Blocks","Récompense / Temps":"Reward / Block Time",
    "Cible ~60 s":"Target ~60 s","Pot de Listing (2 %)":"Listing Treasury (2%)",
    "Fin du Testnet & Mainnet :":"Testnet End & Mainnet:",
    "20 000 blocs ou 27 janvier 2027 · 1 % Mainnet (210 000 CURA) distribués au prorata · Snapshot annoncé 72 h avant":"20,000 blocks or January 27, 2027 · 1% Mainnet (210,000 CURA) distributed pro-rata · Snapshot announced 72h in advance",
    "Évolution du Hashrate":"Hashrate Evolution","Données réelles":"Real live data","Difficulté":"Difficulty","7J":"7D",
    "Production de Blocs (PPLNS vs SOLO)":"Block Production (PPLNS vs SOLO)","25 derniers blocs · Intervalles & mode":"Last 25 blocks · Intervals & mode",
    "Minage PPLNS (Recommandé)":"PPLNS Mining (Recommended)","Fenêtre 500 shares · Frais 2 %":"500-share window · 2% fee",
    "Paiements proportionnels directs dans la coinbase de chaque bloc PPLNS trouvé.":"Direct proportional payouts in the coinbase of every PPLNS block found.",
    "Minage SOLO Direct":"Direct SOLO Mining","100 % du bloc · 0 % frais":"100% of block · 0% fee",
    "Info Réseau :":"Network Notice:",
    "le minage":"SOLO mining","va prochainement passer":"will soon transition to","en local sur votre propre PC":"local mode on your own PC",
    "(via votre propre":"(via your own","connecté en P2P) afin de renforcer et décentraliser le réseau CuraHash.":"connected over P2P) to strengthen and decentralize the CuraHash network.",
    "Minez en SOLO directement sur votre nœud local (":"Mine SOLO directly on your local node (",
    "Binaires officiels (Linux x86_64 CUDA/OpenCL/CPU) :":"Official binaries (Linux x86_64 CUDA/OpenCL/CPU):",
    "· Port P2P":"· P2P Port","Télécharger cura-miner (.tar.gz)":"Download cura-miner (.tar.gz)","Télécharger cura-node (GitHub) ↗":"Download cura-node (GitHub) ↗",
    "Workers Connectés":"Connected Workers","Worker ↕":"Worker ↕","Adresse ↕":"Address ↕","Mode":"Mode",
    "Hashrate ↕":"Hashrate ↕","Diff Share":"Share Diff","Shares OK / Rej ↕":"Shares OK / Rej ↕","Dernière activité":"Last seen",
    "Réseau (SOLO)":"Network (SOLO)","À jour":"Up to date","⚠ MAJ requise":"⚠ Update needed",
    "Historique des Blocs & Récompenses":"Block & Reward History","Bloc":"Block","Mineur":"Miner","Récompense":"Reward",
    "Copier":"Copy","Aucun worker actif.":"No active workers.","Collecte des mesures réelles en cours…":"Collecting live measurements…",
    "Collecte de la difficulté…":"Collecting difficulty data…",
    // Miner (/miner)
    "Statistiques Mineur":"Miner Statistics","Saisis ton adresse cura1… ci-dessous":"Enter your cura1… address below",
    "Afficher":"Show","⚠ Mise à jour du mineur recommandée":"⚠ Miner update recommended",
    "Un de vos workers a un taux de shares rejetés élevé (ancienne version de":"One of your workers has a high rejected share rate (outdated version of",
    "). Téléchargez la dernière archive (":"). Download the latest archive (",
    ") pour passer à":") to reach","0 % de rejet":"0% rejects","Télécharger la MAJ (.tar.gz)":"Download Update (.tar.gz)",
    "Solde Confirmé":"Confirmed Balance","Part Testnet —":"Testnet Share —","Hashrate Personnel":"Personal Hashrate",
    "Part PPLNS (500)":"PPLNS Share (500)","Est. / bloc PPLNS":"Est. / PPLNS block","Shares Acceptés":"Accepted Shares",
    "Mes Workers":"My Workers","← Retour à la Pool":"← Back to Pool","Shares OK / Rej":"Shares OK / Rej","Dernier vu":"Last seen",
    "En ligne":"Online","Hors ligne":"Offline","Paiements & Blocs Récents":"Recent Payouts & Blocks",
    "Type":"Type","Montant":"Amount","Date":"Date","En attente d'une adresse…":"Waiting for an address…",
    "Aucun worker enregistré pour cette adresse.":"No workers recorded for this address.",
    "Aucun paiement récent enregistré.":"No recent payouts recorded.",
    // Blocks & Explorer
    "Historique des blocs validés avec méthode (PPLNS / SOLO) et preuve scientifique associée":"History of validated blocks with method (PPLNS / SOLO) and associated scientific proof",
    "Rechercher":"Search","Total Blocs":"Total Blocks","Depuis #1":"Since #1","Récompense Bloc":"Block Reward",
    "Tous":"All","Clique sur un bloc pour voir sa fiche complète & sa Preuve Scientifique":"Click any block to inspect its full record & Scientific Proof",
    "Hauteur":"Height","Hash":"Hash","Méthode":"Method","← Précédent":"← Prev","Suivant →":"Next →","Précédent":"Prev",
    "Fermer ✕":"Close ✕","Exporter CSV":"Export CSV","Hash complet":"Full Hash","Bloc précédent":"Previous Block",
    "Transactions":"Transactions","Formule / Ligand":"Formula / Ligand","Score d'affinité":"Affinity Score",
    "Algorithme":"Algorithm","MolHash-V3 (68.7B) · déterministe bit-à-bit":"MolHash-V3 (68.7B) · bit-exact deterministic",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer",
    "Recherche instantanée par adresse (":"Instant lookup by address (",
    "), hash de transaction, hash de bloc ou hauteur":"), transaction hash, block hash, or height",
    "Hauteur de Chaîne":"Chain Height","Blocs confirmés":"Confirmed blocks","En attente":"Pending",
    "Derniers Blocs":"Latest Blocks","Vue complète →":"Full view →","Activité & Transactions Récentes":"Recent Activity & Transactions",
    "Adresse":"Address","Ouvrir":"Open","Aucune transaction.":"No transactions.","Fiche Adresse":"Address Record",
    "Stats Mineur →":"Miner Stats →","Fiche Transaction":"Transaction Record","Expéditeur":"Sender","Destinataire":"Recipient",
    "Frais":"Fee","Statut / Bloc":"Status / Block","Bloc introuvable.":"Block not found.","Transaction introuvable.":"Transaction not found.",
    // Science (/science)
    "Criblage déterministe MolHash-V3 · Recertification 3D AutoDock Vina 1.2.7 + filtres médicinaux RDKit (PAINS, Brenk, Lipinski, Veber)":"Deterministic MolHash-V3 screening · AutoDock Vina 1.2.7 3D recertification + RDKit medicinal filters (PAINS, Brenk, Lipinski, Veber)",
    "Export CSV":"Export CSV","Cadre Méthodologique & Transparence":"Methodological Framework & Transparency",
    "Les scores AutoDock Vina 1.2.7 et les métriques de criblage sont des":"AutoDock Vina 1.2.7 scores and screening metrics are",
    "prédictions informatiques":"computational predictions",
    "de priorisation de candidats ; ils ne prouvent pas une efficacité clinique et nécessitent des validations expérimentales en laboratoire (":"for candidate prioritization; they do not prove clinical efficacy and require experimental laboratory validation (",
    "Cibles PDB":"PDB Targets","Certifiées Vina":"Vina Certified","Analysées 3D":"3D Analyzed",
    "Blocs Scientifiques":"Scientific Blocks","Candidats on-chain":"On-chain candidates","Meilleur Score Vina":"Best Vina Score",
    "Plus négatif = plus fort":"More negative = stronger",
    "Sélectionne une molécule dans le catalogue ci-dessous pour inspecter sa structure 3D (.SDF)":"Select any molecule in the catalog below to inspect its 3D structure (.SDF)",
    "Visualiseur 3D WebGL (3Dmol.js · Protéine PDB + Ligand)":"WebGL 3D Viewer (3Dmol.js · PDB Protein + Ligand)",
    "Protéine PDB: OFF":"PDB Protein: OFF","Protéine PDB: ON":"PDB Protein: ON","Rotation":"Spin",
    "Détails & Contexte de Docking":"Docking Details & Context","Clique sur une ligne du catalogue":"Click a row in the catalog",
    "Citation BibTeX :":"BibTeX Citation:","Catalogue Moléculaire (Clique sur une ligne pour la voir en 3D)":"Molecular Catalog (Click any row to inspect in 3D)",
    "Toutes":"All","Certifiées uniquement":"Certified only","Famille & SMILES":"Family & SMILES",
    "Filtres Médicinaux":"Medicinal Filters","Exports":"Exports","Voir 3D":"View 3D",
    "10 Cibles Thérapeutiques PDB":"10 Therapeutic PDB Targets","Rotation déterministe sur chaque bloc CuraHash":"Deterministic rotation on every CuraHash block",
    "Scientific Evidence — Méthodologie, Cibles PDB & Reproductibilité":"Scientific Evidence — Methodology, PDB Targets & Reproducibility",
    "PROTOCOLE & LOGICIELS":"PROTOCOL & SOFTWARE","Pipeline déterministe vérifiable":"Verifiable Deterministic Pipeline",
    "1. Criblage déterministe":"1. Deterministic screening","MolHash-V3 (68,7 Md combinaisons)":"MolHash-V3 (68.7B combinations)",
    "lié au consensus PoUW.":"bound to PoUW consensus.","2. Conformères 3D & filtres médicinaux":"2. 3D conformers & medicinal filters",
    "3. Recertification 3D indépendante par":"3. Independent 3D recertification with",
    "sur les structures cristallographiques RCSB PDB officielles.":"against official RCSB PDB crystal structures.",
    "VALIDATION STATISTIQUE & LIMITES":"STATISTICAL VALIDATION & LIMITS","Contexte ChEMBL & contrôle négatif":"ChEMBL Context & Negative Control",
    "Les benchmarks internes contre des composés actifs ChEMBL et leurres physico-chimiques (":"Internal benchmarks against ChEMBL active compounds and physicochemical decoys (",
    ") servent uniquement à calibrer la fonction de score. Un":") are used solely to calibrate the scoring function. A",
    "ROC-AUC élevé sur un petit échantillon ciblé":"high ROC-AUC on a small targeted calibration set",
    "reflète une séparation sur ce jeu de calibration,":"reflects separation on that calibration set,",
    "pas une généralisation universelle ni une preuve clinique":"not universal generalization or clinical proof",
    ". Toute molécule candidate reste un résultat":". Every candidate molecule remains an",
    "devant être synthétisé et testé en laboratoire (":"requiring chemical synthesis and laboratory testing (",
    "Structure Cristallographique (RCSB PDB)":"Crystal Structure (RCSB PDB)","Fichier 3D Local":"Local 3D File","Source Officielle":"Official Source",
    "Ribosome 50S / cible antibactérienne":"50S Ribosome / antibacterial target",
    "Protéase NS2B-NS3 (Flavivirus / Dengue)":"NS2B-NS3 Protease (Flavivirus / Dengue)",
    "Enzyme cible antimicrobienne (RCSB 3IUT)":"Antimicrobial target enzyme (RCSB 3IUT)",
    "Cible bactérienne à haute priorité (RCSB 3QGT)":"High-priority bacterial target (RCSB 3QGT)",
    "Cible enzymatique pathogène (RCSB 3UE3)":"Pathogen enzymatic target (RCSB 3UE3)",
    "Cible structurale validée (RCSB 3UHM)":"Validated structural target (RCSB 3UHM)",
    "Cible protéique antibactérienne (RCSB 4K4O)":"Antibacterial protein target (RCSB 4K4O)",
    "(Tuberculose)":"(Tuberculosis)",
    "Cible protéique validée (RCSB 5E1L)":"Validated protein target (RCSB 5E1L)",
    "Protéase principale Mpro (SARS-CoV-2)":"Main Protease Mpro (SARS-CoV-2)",
    "Propriétés":"Properties","Filtres RDKit":"RDKit Filters","Logiciels":"Software","Données 3D":"3D Data",".PDB Protéine":".PDB Protein",
    "Meilleure affinité":"Best affinity","Candidats":"Candidates","Score Vina 1.2.7":"Vina 1.2.7 Score"
  };
  const CH_EN_TO_FR = {
    "Turning Computing Power Into Scientific Discovery.":"Transformer la Puissance de Calcul en Découverte Scientifique.",
    "CuraHash is a decentralized scientific computing network transforming distributed GPU power into verifiable molecular research.":"CuraHash est un réseau de calcul scientifique décentralisé qui transforme la puissance GPU distribuée en recherche moléculaire vérifiable.",
    "Start Mining":"Commencer à miner","Explore Scientific Results":"Explorer les Résultats Scientifiques",
    "Network Hashrate":"Hashrate Réseau","Active Miners":"Mineurs Actifs","Active Workers":"Workers Actifs",
    "Blocks Mined":"Blocs Minés","Docking Certified":"Docking Certifié","Total Rewards":"Récompenses Totales",
    "Mining Operations Dashboard":"Tableau de Bord Opérations Minage",
    "Scientific Research Explorer":"Explorateur de Recherche Scientifique",
    "In-silico computational research · Not clinically validated medicines":"Recherche informatique in silico · Ne constitue pas un médicament validé cliniquement",
    "Loading…":"Chargement…","No data":"Aucune donnée"
  };
  const CH_PH_EN = {
    "Filtrer adresse ou worker…":"Filter address or worker…",
    "Suivre mon adresse cura1… (page dédiée)":"Track my cura1… address (dedicated page)",
    "Adresse cura1..., hash TX, hash de bloc ou hauteur (ex: 120)…":"cura1... address, TX hash, block hash, or height (e.g. 120)…",
    "Filtrer PDB, famille ou SMILES…":"Filter PDB, family, or SMILES…",
    "Rechercher par hauteur (#120) ou hash…":"Search by height (#120) or hash…"
  };
  function chTranslateDynamic(txt, lang){
    if(lang === 'en'){
      return txt
        .replace(/Bloc #/g, 'Block #')
        .replace(/Dernier #/g, 'Latest #')
        .replace(/ shares acceptés/g, ' shares accepted')
        .replace(/ nœuds P2P/g, ' P2P nodes')
        .replace(/Moy\. (\d+) s \/ bloc/g, 'Avg. $1 s / block')
        .replace(/il y a (\d+ [smhj])/g, '$1 ago')
        .replace(/Rejets : /g, 'Rejected: ')
        .replace(/ en ligne \/ (\d+) worker\(s\)/g, ' online / $1 worker(s)')
        .replace(/Part Mainnet ≈ /g, 'Mainnet Share ≈ ')
        .replace(/Part Testnet au prorata/g, 'Pro-rata Testnet share')
        .replace(/\/ 20 000 blocs/g, '/ 20,000 blocks')
        .replace(/ points réels · Pic /g, ' real points · Peak ')
        .replace(/Évolution Difficulté LWMA \(/g, 'LWMA Difficulty Evolution (')
        .replace(/ blocs · Pic /g, ' blocks · Peak ')
        .replace(/\/ bloc PPLNS/g, '/ PPLNS block');
    }
    return txt;
  }
  const CH_ORIG = new WeakMap();
  const CH_LAST = new WeakMap();
  const CH_PH_ORIG = new WeakMap();
  function applyChLang(lang){
    document.documentElement.lang = lang;
    localStorage.setItem('cura_lang', lang);
    document.querySelectorAll('.ch-lang-btn').forEach(b=> b.classList.toggle('active', b.getAttribute('data-lang')===lang));
    const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    let n;
    while((n = w.nextNode())){
      if(!n.parentElement || /^(SCRIPT|STYLE|TEXTAREA|INPUT)$/.test(n.parentElement.tagName)) continue;
      const cur = n.nodeValue;
      if(!CH_ORIG.has(n) || (CH_LAST.has(n) && cur !== CH_LAST.get(n))) CH_ORIG.set(n, cur);
      const orig = CH_ORIG.get(n);
      const trimmed = orig.trim();
      let target;
      if(lang === 'fr'){
        const mapped = CH_EN_TO_FR[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : orig;
      } else {
        const mapped = CH_FR_TO_EN[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : chTranslateDynamic(orig, 'en');
      }
      if(n.nodeValue !== target) n.nodeValue = target;
      CH_LAST.set(n, target);
    }
    document.querySelectorAll('input[placeholder]').forEach(inp=>{
      if(!CH_PH_ORIG.has(inp)) CH_PH_ORIG.set(inp, inp.placeholder);
      const orig = CH_PH_ORIG.get(inp);
      inp.placeholder = lang === 'en' ? (CH_PH_EN[orig] || orig) : orig;
    });
  }
  window.__chSetLang = applyChLang;
  const initLang = localStorage.getItem('cura_lang') || 'fr';
  setTimeout(()=>applyChLang(initLang), 100);
  setInterval(()=>{
    const l = localStorage.getItem('cura_lang') || 'fr';
    if(l === 'en') applyChLang('en');
  }, 2500);

  // Zero-dependency, 100% CSP-safe interactive 3D MOL/SDF Molecular Renderer (real 3D X/Y/Z atoms + bonds)
  window.chMol3D = function(container, sdfText, opts){
    opts = opts || {};
    const lines = String(sdfText||'').split(String.fromCharCode(10));
    if(lines.length < 5) return null;
    const counts = lines[3] || '';
    const nAtoms = parseInt(counts.slice(0,3).trim(), 10) || 0;
    const nBonds = parseInt(counts.slice(3,6).trim(), 10) || 0;
    if(!nAtoms) return null;
    const rawAtoms = [], rawBonds = [], countsEl = {};
    for(let i=0;i<nAtoms;i++){
      const L = lines[4+i] || '';
      const x = parseFloat(L.slice(0,10)), y = parseFloat(L.slice(10,20)), z = parseFloat(L.slice(20,30));
      const el = (L.slice(31,34).trim() || 'C').toUpperCase();
      if(!isFinite(x)) continue;
      countsEl[el] = (countsEl[el]||0) + 1;
      rawAtoms.push({x,y,z,el});
    }
    if(!rawAtoms.length) return null;
    for(let i=0;i<nBonds;i++){
      const L = lines[4+nAtoms+i] || '';
      const a = (parseInt(L.slice(0,3).trim(),10)||0)-1;
      const b = (parseInt(L.slice(3,6).trim(),10)||0)-1;
      const ord = parseInt(L.slice(6,9).trim(),10)||1;
      if(a>=0 && b>=0 && a<rawAtoms.length && b<rawAtoms.length) rawBonds.push({a,b,ord});
    }
    // Hide hydrogens by default (standard medicinal chemistry 3D view: PyMOL/ChimeraX) so each scaffold's rings & heteroatoms stand out clearly
    const mapIdx = new Array(rawAtoms.length).fill(-1);
    const atoms = [], bonds = [];
    let cx=0, cy=0, cz=0;
    rawAtoms.forEach((a,idx)=>{
      if(a.el === 'H') return;
      mapIdx[idx] = atoms.length;
      atoms.push({x:a.x, y:a.y, z:a.z, el:a.el});
      cx+=a.x; cy+=a.y; cz+=a.z;
    });
    if(!atoms.length) return null;
    cx/=atoms.length; cy/=atoms.length; cz/=atoms.length;
    let maxR = 1;
    atoms.forEach(a=>{ a.x-=cx; a.y-=cy; a.z-=cz; const r=Math.hypot(a.x,a.y,a.z); if(r>maxR) maxR=r; });
    rawBonds.forEach(b=>{
      const na = mapIdx[b.a], nb = mapIdx[b.b];
      if(na>=0 && nb>=0) bonds.push({a:na, b:nb, ord:b.ord});
    });
    const orderEl = ['C','H','N','O','F','CL','BR','S','P'];
    const formula = orderEl.filter(e=>countsEl[e]).map(e => (e.length>1?e[0]+e.slice(1).toLowerCase():e) + (countsEl[e]>1?countsEl[e]:'')).join('');
    const hudTxt = `${formula} · ${atoms.length} atomes lourds · ${bonds.length} liaisons (H masqués)`;
    const COL = {C:'#35D9E8', N:'#3185FF', O:'#EF4444', S:'#F59E0B', F:'#32D583', CL:'#32D583', BR:'#A78BFA', P:'#F97316', H:'#94A3B8'};
    const RAD = {C:0.42, N:0.40, O:0.39, S:0.48, F:0.36, CL:0.46, H:0.24};
    container.innerHTML = '';
    const cv = document.createElement('canvas');
    cv.style.cssText = 'width:100%;height:100%;display:block;cursor:grab';
    container.appendChild(cv);
    const ctx = cv.getContext('2d');
    let rx = 0.35, ry = 0.4, zoom = 1.0, spin = opts.spin !== false, style = opts.style || 'stick';
    let drag = false, lx = 0, ly = 0, raf = 0;

    cv.onpointerdown = e => { drag = true; lx = e.clientX; ly = e.clientY; cv.style.cursor='grabbing'; cv.setPointerCapture(e.pointerId); };
    cv.onpointerup = () => { drag = false; cv.style.cursor='grab'; };
    cv.onpointermove = e => { if(!drag) return; ry += (e.clientX-lx)*0.01; rx += (e.clientY-ly)*0.01; lx=e.clientX; ly=e.clientY; };
    cv.onwheel = e => { e.preventDefault(); zoom = Math.max(0.55, Math.min(2.2, zoom * (e.deltaY>0 ? 0.92 : 1.08))); };

    function frame(){
      const dpr = window.devicePixelRatio || 1;
      const w = container.clientWidth || 420, h = container.clientHeight || 340;
      if(cv.width !== Math.round(w*dpr) || cv.height !== Math.round(h*dpr)){ cv.width = Math.round(w*dpr); cv.height = Math.round(h*dpr); }
      ctx.setTransform(dpr,0,0,dpr,0,0);
      const bg = ctx.createRadialGradient(w*0.5,h*0.45,10,w*0.5,h*0.5,Math.max(w,h)*0.65);
      bg.addColorStop(0,'#122238'); bg.addColorStop(1,'#080D18');
      ctx.fillStyle = bg; ctx.fillRect(0,0,w,h);

      if(spin && !drag) ry += 0.008;
      const sx = Math.sin(rx), cxr = Math.cos(rx), sy = Math.sin(ry), cyr = Math.cos(ry);
      const scale = (Math.min(w,h) * 0.37 / maxR) * zoom;
      const proj = atoms.map(a=>{
        const x1 = a.x*cyr + a.z*sy, z1 = -a.x*sy + a.z*cyr;
        const y2 = a.y*cxr - z1*sx, z2 = a.y*sx + z1*cxr;
        const p = 1 / (1 - z2/(maxR*4.5));
        return {x: w/2 + x1*scale*p, y: h/2 - y2*scale*p, z: z2, p, el: a.el};
      });

      const items = [];
      bonds.forEach(b=> items.push({t:'b', z:(proj[b.a].z+proj[b.b].z)/2, b}));
      proj.forEach((p,i)=> items.push({t:'a', z:p.z, p, i}));
      items.sort((u,v)=> u.z - v.z);

      items.forEach(it=>{
        if(it.t==='b'){
          const p1 = proj[it.b.a], p2 = proj[it.b.b];
          const dx = p2.x-p1.x, dy = p2.y-p1.y, len = Math.hypot(dx,dy)||1;
          const nx = -dy/len*2.3, ny = dx/len*2.3;
          ctx.strokeStyle = style==='surface' ? 'rgba(139,155,178,0.45)' : 'rgba(148,163,184,0.72)';
          ctx.lineWidth = Math.max(1.5, 2.8 * ((p1.p+p2.p)/2));
          ctx.lineCap = 'round';
          if(it.b.ord === 2){
            ctx.beginPath(); ctx.moveTo(p1.x+nx,p1.y+ny); ctx.lineTo(p2.x+nx,p2.y+ny); ctx.stroke();
            ctx.beginPath(); ctx.moveTo(p1.x-nx,p1.y-ny); ctx.lineTo(p2.x-nx,p2.y-ny); ctx.stroke();
          } else {
            ctx.beginPath(); ctx.moveTo(p1.x,p1.y); ctx.lineTo(p2.x,p2.y); ctx.stroke();
          }
        } else {
          const p = it.p, col = COL[p.el] || '#35D9E8';
          const baseR = (RAD[p.el] || 0.4) * scale * p.p * (style==='surface' ? 1.85 : 0.72);
          if(style==='surface'){
            ctx.fillStyle = col + '26';
            ctx.beginPath(); ctx.arc(p.x, p.y, baseR, 0, Math.PI*2); ctx.fill();
            ctx.strokeStyle = col + '55'; ctx.lineWidth = 1; ctx.stroke();
          } else {
            const g = ctx.createRadialGradient(p.x-baseR*0.32, p.y-baseR*0.32, baseR*0.1, p.x, p.y, baseR);
            g.addColorStop(0, '#FFFFFF'); g.addColorStop(0.28, col); g.addColorStop(1, '#081222');
            ctx.fillStyle = g;
            ctx.beginPath(); ctx.arc(p.x, p.y, Math.max(3, baseR), 0, Math.PI*2); ctx.fill();
            if(p.el !== 'C' && baseR > 5.5){
              ctx.fillStyle = '#FFFFFF';
              ctx.font = '700 ' + Math.round(Math.min(11, baseR*1.1)) + 'px monospace';
              ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
              ctx.fillText(p.el, p.x, p.y + 0.5);
            }
          }
        }
      });
      ctx.fillStyle = 'rgba(139,155,178,0.85)';
      ctx.font = '11px monospace';
      ctx.textAlign = 'left'; ctx.textBaseline = 'top';
      ctx.fillText(hudTxt, 12, 10);
      raf = requestAnimationFrame(frame);
    }
    frame();
    return {
      setStyle: s => { style = s; },
      toggleSpin: () => { spin = !spin; },
      reset: () => { rx = 0.35; ry = 0.4; zoom = 1.0; },
      destroy: () => cancelAnimationFrame(raf)
    };
  };
})();
</script>
<script>
function showRes(html){
  const el = document.getElementById('exResult');
  el.innerHTML = html; el.style.display = 'block';
  el.scrollIntoView({behavior:'smooth', block:'nearest'});
}

async function inspectAddress(addr){
  const [acc, txs] = await Promise.all([
    fetch('/api/account/' + encodeURIComponent(addr)).then(r=>r.json()).catch(()=>({})),
    fetch('/api/address/' + encodeURIComponent(addr) + '/txs').then(r=>r.json()).catch(()=>({transactions:[]})),
  ]);
  const list = (txs.transactions||txs||[]).slice(0,25);
  const rows = list.map(t=>`<tr>
    <td><span class="ch-badge ${t.type==='coinbase'?'ch-badge-teal':'ch-badge-cyan'}">${t.type||'tx'}</span></td>
    <td class="mono small">${chShort(t.txid||t.hash,10,6)}</td>
    <td class="mono c-green">${t.amount_cura!=null?Number(t.amount_cura).toFixed(4)+' CURA':((Number(t.amount_mol||0)/1e8).toFixed(4)+' CURA')}</td>
    <td class="mono">#${t.block_height??'—'}</td>
    <td class="muted small">${chAgo(t.timestamp)}</td>
  </tr>`).join('') || '<tr><td colspan="5" class="muted">Aucune transaction.</td></tr>';
  showRes(`<div class="ch-card-head">
      <h2 class="ch-card-title">Fiche Adresse <span class="ch-badge ch-badge-cyan">Compte</span></h2>
      <div style="display:flex;gap:8px">
        <a class="ch-btn ch-btn-teal ch-btn-sm" href="/miner?addr=${encodeURIComponent(addr)}">Stats Mineur →</a>
        <button class="ch-btn ch-btn-sm" onclick="document.getElementById('exResult').style.display='none'">Fermer ✕</button>
      </div>
    </div>
    <div class="ch-kv-grid" style="margin-bottom:14px">
      <div class="k">Adresse</div><div class="v mono">${addr}</div>
      <div class="k">Solde Confirmé</div><div class="v mono c-green"><strong>${acc.balance_cura!=null?Number(acc.balance_cura).toFixed(6)+' CURA':(acc.balance||'0 CURA')}</strong></div>
      <div class="k">Nonce</div><div class="v mono">${acc.nonce ?? 0}</div>
    </div>
    <div class="ch-table-wrap"><table class="ch-table"><thead><tr><th>Type</th><th>TX</th><th>Montant</th><th>Bloc</th><th>Âge</th></tr></thead><tbody>${rows}</tbody></table></div>`);
}

async function inspectBlock(id){
  const b = await fetch('/api/block/' + encodeURIComponent(id)).then(r=>r.json()).catch(()=>null);
  if(!b || b.error){ showRes('<p class="c-red">Bloc introuvable.</p>'); return; }
  const hdr = b.header || b;
  const aff = b.affinity_kcal!=null ? Number(b.affinity_kcal).toFixed(3)+' kcal/mol' : (hdr.affinity_mkcal!=null ? (Number(hdr.affinity_mkcal)/1000).toFixed(3)+' kcal/mol' : '—');
  showRes(`<div class="ch-card-head">
      <h2 class="ch-card-title">Fiche Bloc #${hdr.height ?? b.height ?? id} <span class="ch-badge ch-badge-purple">Scientific Proof</span></h2>
      <button class="ch-btn ch-btn-sm" onclick="document.getElementById('exResult').style.display='none'">Fermer ✕</button>
    </div>
    <div class="ch-kv-grid">
      <div class="k">Hash</div><div class="v mono">${b.hash || hdr.hash || '—'}</div>
      <div class="k">Précédent</div><div class="v mono">${hdr.prev_hash || b.prev_hash || '—'}</div>
      <div class="k">Timestamp</div><div class="v">${hdr.timestamp?new Date(hdr.timestamp*1000).toLocaleString():'—'}</div>
      <div class="k">Difficulté</div><div class="v mono">${Number(hdr.difficulty??b.difficulty??0).toLocaleString()}</div>
      <div class="k">Cible PDB</div><div class="v mono c-cyan">${hdr.target_id || b.target_id || '—'}</div>
      <div class="k">Affinité MolHash-V3</div><div class="v mono c-purple"><strong>${aff}</strong></div>
    </div>`);
}

async function inspectTx(hash){
  const t = await fetch('/api/tx/' + encodeURIComponent(hash)).then(r=>r.json()).catch(()=>null);
  if(!t || t.error){ showRes('<p class="c-red">Transaction introuvable.</p>'); return; }
  showRes(`<div class="ch-card-head">
      <h2 class="ch-card-title">Fiche Transaction</h2>
      <button class="ch-btn ch-btn-sm" onclick="document.getElementById('exResult').style.display='none'">Fermer ✕</button>
    </div>
    <div class="ch-kv-grid">
      <div class="k">Hash</div><div class="v mono">${t.txid || hash}</div>
      <div class="k">Expéditeur</div><div class="v mono">${t.from || 'Coinbase'}</div>
      <div class="k">Destinataire</div><div class="v mono">${t.to || '—'}</div>
      <div class="k">Montant</div><div class="v mono c-green">${t.amount_cura ?? '—'} CURA</div>
      <div class="k">Frais</div><div class="v mono">${t.fee_cura ?? 0} CURA</div>
      <div class="k">Statut / Bloc</div><div class="v"><span class="ch-badge ch-badge-green">${t.status||'Confirmée'}</span> · Bloc #${t.block_height ?? '—'}</div>
    </div>`);
}

async function runSearch(){
  const q = (document.getElementById('exSearch').value||'').trim();
  if(!q) return;
  if(q.startsWith('cura1')) return inspectAddress(q);
  if(/^#?\d+$/.test(q)) return inspectBlock(q.replace(/^#/,''));
  const tr = await fetch('/api/tx/' + encodeURIComponent(q));
  if(tr.ok) return inspectTx(q);
  return inspectBlock(q);
}

async function loadExplorer(){
  const [info, blks, txs, treas] = await Promise.all([
    fetch('/api/info').then(r=>r.json()),
    fetch('/api/blocks').then(r=>r.json()),
    fetch('/api/txs/recent').then(r=>r.json()).catch(()=>({transactions:[]})),
    fetch('/api/treasury').then(r=>r.json()).catch(()=>({})),
  ]);
  document.getElementById('exHeight').textContent = '#'+Number(info.height||0).toLocaleString();
  document.getElementById('exDiff').textContent = Number(info.difficulty||0).toLocaleString();
  document.getElementById('exMempool').textContent = Number(txs.mempool_count ?? info.mempool_size ?? 0);
  document.getElementById('exTreas').textContent = Number(treas.balance_cura||0).toFixed(2)+' tCURA';

  document.getElementById('exBlocks').innerHTML = (blks.blocks||[]).slice(0,12).map(b=>{
    const isP = Number(b.payouts||1) > 1;
    return `<tr class="clickable" onclick="inspectBlock(${b.height})">
      <td class="mono"><strong>#${b.height}</strong></td>
      <td class="mono muted">${chShort(b.hash,8,5)}</td>
      <td>${isP?'<span class="ch-badge ch-badge-cyan">PPLNS</span>':'<span class="ch-badge ch-badge-amber">SOLO</span>'}</td>
      <td class="mono">${b.target_id||'—'}</td>
      <td class="muted">${chAgo(b.timestamp)}</td>
    </tr>`;
  }).join('');

  document.getElementById('exTxs').innerHTML = (txs.transactions||[]).slice(0,12).map(t=>{
    return `<tr class="clickable" onclick="${t.txid?`inspectTx('${t.txid}')`:`inspectBlock(${t.block_height||0})`}">
      <td><span class="ch-badge ${t.type==='coinbase'?'ch-badge-teal':'ch-badge-cyan'}">${t.type||'tx'}</span></td>
      <td class="mono"><a href="javascript:void(0)" onclick="event.stopPropagation();inspectAddress('${t.to||''}')">${chShort(t.to,10,5)}</a></td>
      <td class="mono c-green">${Number(t.amount_cura||0).toFixed(3)} CURA</td>
      <td class="mono">#${t.block_height??'—'}</td>
    </tr>`;
  }).join('') || '<tr><td colspan="4" class="muted">No data</td></tr>';
}
loadExplorer();
setInterval(loadExplorer, 15000);
</script>
</body>
</html>"###;

const SCIENCE_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Scientific Research Explorer (3D AutoDock Vina 1.2.7 &amp; RDKit) — CuraHash</title>
<link rel="stylesheet" href="/theme.css">
<script src="/3dmol-min.js" defer></script>
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-brand-tag">Testnet</span>
    </a>
    <div class="ch-links" id="chNavLinks"><a href="/" class="">Accueil</a><a href="/pool" class="">Minage</a><a href="/blocks" class="">Blocs</a><a href="/explorer" class="">Explorateur</a><a href="/science" class="active">Science</a><a href="/research-observatory" class="">Observatory</a><a href="/wallet" class="">Wallet</a><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Docs</a><a href="#contact" onclick="openChContact(event)">Contact</a></div>
    <div class="ch-nav-right">
      <div class="ch-net-pill" id="chNetPill"><span class="ch-dot"></span><span class="mono" id="chNavHeight">Testnet Live</span></div>
      <div class="ch-lang">
        <button class="ch-lang-btn active" data-lang="fr" onclick="window.__chSetLang&&window.__chSetLang('fr')">FR</button>
        <button class="ch-lang-btn" data-lang="en" onclick="window.__chSetLang&&window.__chSetLang('en')">EN</button>
      </div>
      <a class="ch-btn ch-btn-primary ch-nav-cta" href="/pool">Start Mining</a>
      <button class="ch-nav-burger" aria-label="Menu" onclick="document.getElementById('chNavLinks').classList.toggle('open')">&#9776;</button>
    </div>
  </nav>
</header>
<div id="ch-node-update-banner" style="background:linear-gradient(90deg,rgba(245,158,11,.18),rgba(239,68,68,.16),rgba(245,158,11,.18));border-bottom:1px solid rgba(245,158,11,.45);color:#fef3c7;padding:10px 16px;font-size:13px;line-height:1.45;text-align:center;">
  <div style="max-width:1200px;margin:0 auto;display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:8px 14px;">
    <span style="background:#f59e0b;color:#0b1120;font-weight:800;padding:2px 8px;border-radius:999px;font-size:11px;letter-spacing:.04em;">NODE OPERATORS / OPÉRATEURS DE NŒUDS</span>
    <span><strong>Rotation des maladies active (#2120+ · Cancer → Alzheimer → Parkinson → AMR) :</strong> mettez à jour votre nœud (<code style="background:rgba(15,23,42,.7);padding:2px 6px;border-radius:4px;color:#fde68a;">git pull &amp;&amp; cargo build --release --bin cura-node</code>) · <em>Node operators: please rebuild cura-node to stay synced.</em> <span style="color:#86efac;font-weight:600;">Miners v1.1.0: NO update needed / Mineurs : aucune MAJ requise.</span></span>
  </div>
</div>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin-bottom:6px">
        <span class="ch-badge ch-badge-purple mono">ENGINE VERSION: MOLHASH-V3</span>
        <span class="ch-badge ch-badge-green mono">10/10 STRUCTURAL POSITIVE CONTROLS PASSED</span>
        <span class="ch-badge">Public Testnet V3 (Isolated from V2)</span>
      </div>
      <h1>Scientific Research Explorer</h1>
      <p>Criblage déterministe MolHash-V3 · Certifieur V3 strict hors chaîne : AutoDock Vina 1.2.7 (3 seeds) + Vinardo + decoys appariés + RDKit (PAINS, Brenk, Lipinski, Veber, SA Score)</p>
    </div>
    <div style="display:flex;gap:8px;flex-wrap:wrap">
      <a class="ch-btn ch-btn-teal ch-btn-sm" href="/api/certified.sdf">Multi-SDF 3D</a>
      <a class="ch-btn ch-btn-sm" href="/api/certified">JSON</a>
      <a class="ch-btn ch-btn-sm" href="/api/certified/bundle.json">FAIR JSON</a>
      <button class="ch-btn ch-btn-sm" type="button" onclick="exportFilteredCsv()">Export CSV (filtré)</button>
      <a class="ch-btn ch-btn-sm" href="/research-observatory">Observatory →</a>
    </div>
  </div>

  <!-- Methodological & In-Silico Context Notice -->
  <div class="ch-card" style="padding:12px 16px;margin-bottom:16px;border-color:rgba(155,124,255,.35);background:rgba(155,124,255,.06)">
    <span class="ch-badge ch-badge-purple" style="margin-right:8px">Cadre Méthodologique &amp; Transparence</span>
    <span class="small muted">Les scores AutoDock Vina 1.2.7 et les métriques de criblage sont des <strong>prédictions informatiques <em>in silico</em></strong> de priorisation de candidats ; ils ne prouvent pas une efficacité clinique et nécessitent des validations expérimentales en laboratoire (<em>wet-lab</em>).</span>
  </div>

  <!-- 5 Scientific KPIs -->
  <div class="ch-kpi-grid ch-kpi-grid-5">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Cibles PDB</div><div class="ch-kpi-val c-purple" id="scTargets">10</div><div class="ch-kpi-sub">RCSB Protein Data Bank</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Certifiées Vina</div><div class="ch-kpi-val c-green" id="scCert">—</div><div class="ch-kpi-sub">PAINS=0 · Brenk=0 · Veber</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Analysées 3D</div><div class="ch-kpi-val c-cyan" id="scTot">—</div><div class="ch-kpi-sub">AutoDock Vina 1.2.7</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs Scientifiques</div><div class="ch-kpi-val" id="scBlocks">—</div><div class="ch-kpi-sub">Candidats on-chain</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Meilleur Score Vina</div><div class="ch-kpi-val c-blue" id="scBest">—</div><div class="ch-kpi-sub">Plus négatif = plus fort</div></div>
  </div>

  <!-- Interactive 3D Molecular Viewer Stage -->
  <section class="ch-grid-2" style="margin-top:18px;align-items:stretch">
    <div class="ch-mol-stage">
      <div class="ch-mol-canvas" id="sci3d" style="height:360px">
        <div id="sci3dMsg" style="position:absolute;inset:0;display:flex;align-items:center;justify-content:center;color:var(--muted);font-size:13px">
          Sélectionne une molécule dans le catalogue ci-dessous pour inspecter sa structure 3D (.SDF)
        </div>
      </div>
      <div class="ch-mol-bar">
        <span class="mono" id="v3dTitle">Visualiseur 3D WebGL (3Dmol.js · Protéine PDB + Ligand)</span>
        <div style="display:flex;gap:5px;flex-wrap:wrap">
          <button class="ch-btn ch-btn-sm" onclick="set3dStyle('cartoon')">Cartoon</button>
          <button class="ch-btn ch-btn-sm" onclick="set3dStyle('surface')">Surface</button>
          <button class="ch-btn ch-btn-sm" onclick="set3dStyle('stick')">Sticks</button>
          <button class="ch-btn ch-btn-sm" onclick="set3dStyle('ballstick')">Ball &amp; Stick</button>
          <button class="ch-btn ch-btn-sm" onclick="set3dStyle('sphere')">Spheres</button>
          <button class="ch-btn ch-btn-sm" id="btnProtToggle" onclick="toggleProtein()">Protéine PDB: OFF</button>
          <button class="ch-btn ch-btn-sm" onclick="toggleSpin()">Rotation</button>
          <button class="ch-btn ch-btn-sm" onclick="reset3d()">Reset</button>
        </div>
      </div>
    </div>

    <div class="ch-card" style="display:flex;flex-direction:column;justify-content:space-between">
      <div>
        <div class="ch-card-head">
          <h2 class="ch-card-title" id="v3dSub">Détails &amp; Contexte de Docking</h2>
          <span class="ch-badge ch-badge-green" id="v3dBadge">—</span>
        </div>
        <div class="ch-kv-grid" id="v3dKv">
          <div class="k">Cible PDB</div><div class="v muted">Clique sur une ligne du catalogue</div>
        </div>
      </div>
      <div style="margin-top:14px">
        <div class="small muted">Citation BibTeX :</div>
        <div class="ch-code-box" id="v3dBib">—</div>
      </div>
    </div>
  </section>

  <!-- Scientific Validation Status Module (4 Explicit Tiers) -->
  <section class="ch-card" id="valCard" style="margin-top:18px">
    <div class="ch-card-head">
      <div>
        <h2 class="ch-card-title">Module de Validation Scientifique (Statut Transparent)</h2>
        <div class="small muted">Aucune simulation in silico ne peut jamais activer EXPERIMENTALLY_VALIDATED</div>
      </div>
      <div id="valExports" style="display:flex;gap:8px;flex-wrap:wrap"></div>
    </div>
    <div id="valSteps" style="display:grid;grid-template-columns:repeat(auto-fit,minmax(175px,1fr));gap:10px;margin:12px 0"></div>
    <div id="valDetail" class="small muted">Sélectionne une molécule dans le catalogue pour consulter son niveau de validation scientifique.</div>
  </section>

  <!-- Scientific Status Nomenclature & Glossary -->
  <section class="ch-card" style="margin-top:18px">
    <div class="ch-card-head">
      <div>
        <h2 class="ch-card-title">Nomenclature des Statuts Scientifiques</h2>
        <div class="small muted"><code>CERTIFIED_IN_SILICO</code> = contrôles computationnels passés (non preuve d'activité biologique) · <code>EXPERIMENTALLY_CONFIRMED</code> = uniquement après essais wet-lab vérifiés</div>
      </div>
      <button class="ch-btn ch-btn-sm" type="button" onclick="const g=document.getElementById('scGlossary');g.style.display=g.style.display==='none'?'grid':'none'">Glossaire (11 statuts)</button>
    </div>
    <div id="scGlossary" style="display:none;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:8px;margin-top:10px;font-size:12px">
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-cyan">CHEM_VALID</strong><br><span class="muted">SMILES canonique et valence RDKit valides.</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-cyan">FILTER_VALID</strong><br><span class="muted">Filtres médicinaux Lipinski, Veber, PAINS=0, Brenk=0 et SA Score.</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-cyan">TARGET_VALID</strong><br><span class="muted">Structure RCSB PDB préparée avec hydrogènes polaires et cofacteurs.</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-green">PC_PASS</strong><br><span class="muted">Contrôle positif HOLO redocké avec RMSD heavy-atom &lt; 2,0 Å.</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono" style="color:#f87171">PC_FAIL</strong><br><span class="muted">Échec du contrôle positif de la cible (candidats non homologables).</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-cyan">DOCK_PASS</strong><br><span class="muted">Pose 3D AutoDock Vina 1.2.7 (3 seeds) sous le seuil d'affinité.</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-cyan">VINARDO_PASS</strong><br><span class="muted">Recalcul indépendant cohérent par la fonction de score Vinardo.</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-cyan">DECOY_PASS</strong><br><span class="muted">Surpasse significativement les leurres physico-chimiques appariés.</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-cyan">GEOMETRY_PASS</strong><br><span class="muted">0 clash stérique (&lt; 2,2 Å) dans la poche réceptrice.</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-green">CERTIFIED_IN_SILICO</strong><br><span class="muted">Tous les contrôles computationnels stricts validés (non clinique).</span></div>
      <div class="ch-step-card" style="padding:8px 10px;margin:0"><strong class="mono c-purple">EXPERIMENTALLY_CONFIRMED</strong><br><span class="muted">Réservé exclusivement aux résultats biologiques wet-lab vérifiés.</span></div>
    </div>
  </section>

  <!-- Searchable & Sortable Molecular Catalog (12 Columns) -->
  <section class="ch-card" style="margin-top:18px">
    <div class="ch-card-head" style="flex-wrap:wrap;gap:10px">
      <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
        <h2 class="ch-card-title">Catalogue Moléculaire (<span id="scCountShown">—</span>)</h2>
        <div class="ch-tabs" id="scTabs">
          <button class="ch-tab active" onclick="setScFilter('all',this)">Toutes</button>
          <button class="ch-tab" onclick="setScFilter('cert',this)">CERTIFIED_IN_SILICO</button>
          <button class="ch-tab" onclick="setScFilter('other',this)">Analysées / Non certifiées</button>
        </div>
      </div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center">
        <input class="ch-input" style="max-width:220px" id="scSearch" placeholder="ID, PDB, protéine, SMILES, InChIKey…" oninput="renderMols()">
        <select class="ch-input" style="max-width:140px" id="scPdbFilter" onchange="renderMols()"><option value="">Toutes PDB</option></select>
        <select class="ch-input" style="max-width:155px" id="scEngineFilter" onchange="renderMols()">
          <option value="">Tous moteurs</option>
          <option value="MolHash-V3">MolHash-V3</option>
          <option value="MolHash-V2">MolHash-V2 (Archive)</option>
        </select>
        <select class="ch-input" style="max-width:170px" id="scSort" onchange="renderMols()">
          <option value="vina">Tri : Score Vina</option>
          <option value="vinardo">Tri : Score Vinardo</option>
          <option value="date">Tri : Plus récents</option>
          <option value="status">Tri : Statut scientifique</option>
        </select>
      </div>
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table" style="font-size:12.5px">
        <thead>
          <tr>
            <th>Candidate ID</th>
            <th>Structure / Famille</th>
            <th>PDB</th>
            <th>MW</th>
            <th>Vina</th>
            <th>Vinardo</th>
            <th>vs Decoys</th>
            <th>PAINS</th>
            <th>Brenk</th>
            <th>SA</th>
            <th>Statut</th>
            <th>Moteur</th>
            <th>Actions</th>
          </tr>
        </thead>
        <tbody id="scBody"><tr><td colspan="13" class="muted">Chargement des résultats scientifiques…</td></tr></tbody>
      </table>
    </div>
  </section>

  <!-- 10 Therapeutic PDB Targets Grid -->
  <div class="ch-section-head">
    <h2>10 Cibles Thérapeutiques PDB</h2>
    <span class="small muted">Rotation déterministe sur chaque bloc CuraHash</span>
  </div>
  <div class="ch-grid-3" id="scCamps"></div>

  <!-- Scientific Evidence & Reproducibility Section -->
  <section class="ch-card" style="margin-top:22px">
    <div class="ch-card-head">
      <h2 class="ch-card-title">Scientific Evidence — Méthodologie, Cibles PDB &amp; Reproductibilité</h2>
      <span class="ch-badge ch-badge-purple">Open Science · FAIR</span>
    </div>
    <div class="ch-grid-2" style="margin-bottom:14px">
      <div class="ch-step-card">
        <div class="ch-step-num c-cyan">PROTOCOLE &amp; LOGICIELS</div>
        <h3>Pipeline déterministe vérifiable</h3>
        <p class="small muted">1. Criblage déterministe <strong>MolHash-V3 (68,7 Md combinaisons)</strong> lié au consensus PoUW.<br>
        2. Conformères 3D &amp; filtres médicinaux <strong>RDKit 2026.09.3</strong> (PAINS, Brenk, Lipinski, Veber, QED, TPSA).<br>
        3. Recertification 3D indépendante par <strong>AutoDock Vina 1.2.7</strong> sur les structures cristallographiques RCSB PDB officielles.</p>
      </div>
      <div class="ch-step-card">
        <div class="ch-step-num c-purple">VALIDATION STATISTIQUE &amp; LIMITES</div>
        <h3>Contexte ChEMBL &amp; contrôle négatif</h3>
        <p class="small muted">Les benchmarks internes contre des composés actifs ChEMBL et leurres physico-chimiques (<em>decoys</em>) servent uniquement à calibrer la fonction de score. Un <strong>ROC-AUC élevé sur un petit échantillon ciblé</strong> reflète une séparation sur ce jeu de calibration, <strong>pas une généralisation universelle ni une preuve clinique</strong>. Toute molécule candidate reste un résultat <em>in silico</em> devant être synthétisé et testé en laboratoire (<em>wet-lab</em>).</p>
      </div>
    </div>
    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:8px;margin-bottom:10px">
      <div>
        <span class="ch-badge ch-badge-green mono">10/10 STRUCTURAL POSITIVE CONTROLS PASSED</span>
        <span class="small muted" style="margin-left:8px">Protocole V3.1-holo-strict · AutoDock Vina 1.2.7 · Hydrogènes polaires · 3 seeds indépendants · RMSD heavy-atom symétrie-corrigé (&lt; 2,0 Å)</span>
      </div>
    </div>
    <p class="small muted" style="margin:0 0 10px">
      <strong>Note d'honnêteté scientifique :</strong> le contrôle positif valide la reproductibilité du redocking structural et <em>non</em> l'activité biologique des nouveaux candidats. Ce panel V3 comporte volontairement une redondance connue sur <strong>3 DNA Gyrase B</strong> (<code>3G7E</code>, <code>4K4O</code>, <code>5MMN</code>) et <strong>2 enoyl-ACP réductases</strong> (<code>4CUZ</code>, <code>4TZK</code>) ; <code>5MMN</code> reste conservée dans le panel actif et l'historique tant qu'un remplacement n'est pas validé.
    </p>
    <div class="ch-table-wrap">
      <table class="ch-table" style="font-size:12.5px">
        <thead><tr><th>PDB</th><th>Protéine</th><th>Organisme / Pathogène</th><th>Ligand HOLO</th><th>Cofacteurs</th><th>RMSD top-1</th><th>Statut</th><th>Protocole &amp; Source</th></tr></thead>
        <tbody>
          <tr><td class="mono"><strong>3QGT</strong></td><td>PfDHFR</td><td><em>Plasmodium falciparum</em></td><td class="mono">CP6</td><td class="mono">NDP</td><td class="mono c-green">0,373 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/3QGT" target="_blank" rel="noopener">RCSB 3QGT ↗</a></td></tr>
          <tr><td class="mono"><strong>7RM2</strong></td><td>Mpro (3CLpro)</td><td>SARS-CoV-2</td><td class="mono">5YJ</td><td class="mono">—</td><td class="mono c-green">0,713 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/7RM2" target="_blank" rel="noopener">RCSB 7RM2 ↗</a></td></tr>
          <tr><td class="mono"><strong>7UT5</strong></td><td>DHODH</td><td><em>Acinetobacter baumannii</em></td><td class="mono">OBR</td><td class="mono">FMN</td><td class="mono c-green">0,799 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/7UT5" target="_blank" rel="noopener">RCSB 7UT5 ↗</a></td></tr>
          <tr><td class="mono"><strong>3G7E</strong></td><td>DNA Gyrase B</td><td><em>Staphylococcus aureus</em></td><td class="mono">B46</td><td class="mono">—</td><td class="mono c-green">0,851 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/3G7E" target="_blank" rel="noopener">RCSB 3G7E ↗</a></td></tr>
          <tr><td class="mono"><strong>4K4O</strong></td><td>DNA Gyrase B</td><td><em>Escherichia coli</em></td><td class="mono">DOO</td><td class="mono">—</td><td class="mono c-green">0,909 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/4K4O" target="_blank" rel="noopener">RCSB 4K4O ↗</a></td></tr>
          <tr><td class="mono"><strong>4CUZ</strong></td><td>FabI (enoyl-ACP réd.)</td><td><em>Staphylococcus aureus</em></td><td class="mono">AEW</td><td class="mono">NDP</td><td class="mono c-green">1,350 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/4CUZ" target="_blank" rel="noopener">RCSB 4CUZ ↗</a></td></tr>
          <tr><td class="mono"><strong>4TZK</strong></td><td>InhA (enoyl-ACP réd.)</td><td><em>Mycobacterium tuberculosis</em></td><td class="mono">641</td><td class="mono">NAD</td><td class="mono c-green">1,510 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/4TZK" target="_blank" rel="noopener">RCSB 4TZK ↗</a></td></tr>
          <tr><td class="mono"><strong>3UHM</strong></td><td>LpxC</td><td><em>Pseudomonas aeruginosa</em></td><td class="mono">RFN</td><td class="mono">ZN</td><td class="mono c-green">1,519 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/3UHM" target="_blank" rel="noopener">RCSB 3UHM ↗</a></td></tr>
          <tr><td class="mono"><strong>2UV0</strong></td><td>LasR</td><td><em>Pseudomonas aeruginosa</em></td><td class="mono">OHN</td><td class="mono">—</td><td class="mono c-green">1,543 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/2UV0" target="_blank" rel="noopener">RCSB 2UV0 ↗</a></td></tr>
          <tr><td class="mono"><strong>5MMN</strong></td><td>DNA Gyrase B</td><td><em>Escherichia coli</em></td><td class="mono">O54</td><td class="mono">—</td><td class="mono c-green">1,742 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td>V3.1 · <a href="https://www.rcsb.org/structure/5MMN" target="_blank" rel="noopener">RCSB 5MMN ↗</a></td></tr>
        </tbody>
      </table>
    </div>
    <details style="margin-top:12px">
      <summary class="small" style="cursor:pointer;color:var(--cyan);font-weight:600">Voir aussi : Panel Saison 2 — Oncologie, Alzheimer &amp; Parkinson (10/10 HOLO &lt; 1,50 Å)</summary>
      <div class="ch-table-wrap" style="margin-top:10px">
        <table class="ch-table" style="font-size:12.5px">
          <thead><tr><th>PDB</th><th>Protéine</th><th>Domaine</th><th>RMSD top-1</th><th>Statut</th><th>Source</th></tr></thead>
          <tbody>
            <tr><td class="mono"><strong>3OG7</strong></td><td>BRAF V600E</td><td>Cancer (Mélanome)</td><td class="mono c-green">0,56 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/3OG7" target="_blank" rel="noopener">RCSB 3OG7 ↗</a></td></tr>
            <tr><td class="mono"><strong>2HYY</strong></td><td>BCR-ABL1</td><td>Cancer (Leucémie)</td><td class="mono c-green">0,78 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/2HYY" target="_blank" rel="noopener">RCSB 2HYY ↗</a></td></tr>
            <tr><td class="mono"><strong>3ERT</strong></td><td>ERα</td><td>Cancer du sein</td><td class="mono c-green">1,16 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/3ERT" target="_blank" rel="noopener">RCSB 3ERT ↗</a></td></tr>
            <tr><td class="mono"><strong>5DS3</strong></td><td>PARP1</td><td>Cancer (Sein / Ovaire)</td><td class="mono c-green">1,46 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/5DS3" target="_blank" rel="noopener">RCSB 5DS3 ↗</a></td></tr>
            <tr><td class="mono"><strong>4EY7</strong></td><td>AChE (Donépézil)</td><td>Alzheimer</td><td class="mono c-green">0,50 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/4EY7" target="_blank" rel="noopener">RCSB 4EY7 ↗</a></td></tr>
            <tr><td class="mono"><strong>4EY6</strong></td><td>AChE (Galantamine)</td><td>Alzheimer</td><td class="mono c-green">0,77 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/4EY6" target="_blank" rel="noopener">RCSB 4EY6 ↗</a></td></tr>
            <tr><td class="mono"><strong>2ZJM</strong></td><td>BACE1</td><td>Alzheimer</td><td class="mono c-green">1,15 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/2ZJM" target="_blank" rel="noopener">RCSB 2ZJM ↗</a></td></tr>
            <tr><td class="mono"><strong>4A79</strong></td><td>MAO-B</td><td>Parkinson</td><td class="mono c-green">0,73 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/4A79" target="_blank" rel="noopener">RCSB 4A79 ↗</a></td></tr>
            <tr><td class="mono"><strong>3PBL</strong></td><td>Dopamine D3R</td><td>Parkinson</td><td class="mono c-green">1,27 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/3PBL" target="_blank" rel="noopener">RCSB 3PBL ↗</a></td></tr>
            <tr><td class="mono"><strong>2V5Z</strong></td><td>MAO-B (Safinamide)</td><td>Parkinson</td><td class="mono c-green">1,39 Å</td><td><span class="ch-badge ch-badge-green">PC_PASS</span></td><td><a href="https://www.rcsb.org/structure/2V5Z" target="_blank" rel="noopener">RCSB 2V5Z ↗</a></td></tr>
          </tbody>
        </table>
      </div>
    </details>
  </section>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <div class="ch-brand" style="margin-bottom:10px"><img src="/logo.svg" alt="CuraHash"><span>CuraHash</span></div>
      <p class="small muted" style="margin:0;max-width:340px">
        CuraHash — Decentralized Computing for Scientific Discovery. Proof-of-Useful-Work blockchain transforming distributed GPU power into deterministic, verifiable molecular docking research.
      </p>
    </div>
    <div>
      <h4>Infrastructure</h4>
      <ul>
        <li><a href="/pool">Mining Pool (PPLNS &amp; SOLO)</a></li>
        <li><a href="/blocks">Blocs Minés</a></li>
        <li><a href="/explorer">Explorateur Blockchain</a></li>
        <li><a href="/wallet">Web Wallet Non-Custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Scientific Research Explorer</a></li>
        <li><a href="/api/certified.sdf">Export Multi-SDF 3D</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR JSON</a></li>
        <li><a href="/api/info">API Publique (/api/info)</a></li>
      </ul>
    </div>
    <div>
      <h4>Communauté &amp; Contact</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub &amp; Documentation</a></li>
        <li><a href="https://github.com/Curahash/curahash/releases" target="_blank" rel="noopener">Téléchargements Binaires</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord Officiel</a></li>
        <li><a href="#contact" onclick="openChContact(event)">Contact &amp; Support</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Open-Source Protocol · MolHash-V3 + AutoDock Vina 1.2.7 + RDKit</span>
    <span class="mono">In-silico computational research · Not clinically validated medicines</span>
  </div>
</footer>
<div id="chContactModal" style="display:none;position:fixed;inset:0;z-index:9999;background:rgba(2,6,23,.78);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;" onclick="if(event.target===this)closeChContact()">
  <div style="background:#0f172a;border:1px solid rgba(56,189,248,.35);border-radius:16px;max-width:480px;width:100%;padding:24px;color:#e2e8f0;box-shadow:0 24px 60px rgba(0,0,0,.6);">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:19px;color:#f8fafc;">Contact CuraHash</h3>
      <button type="button" onclick="closeChContact()" style="background:none;border:none;color:#94a3b8;font-size:22px;cursor:pointer;line-height:1;">&times;</button>
    </div>
    <p style="margin:0 0 14px;font-size:13px;color:#94a3b8;">Laboratoire, chercheur, mineur, opérateur de nœud ou partenaire ? Votre message arrive directement dans notre boîte privée CuraHash.</p>
    <form id="chContactForm" onsubmit="submitChContact(event)" style="display:flex;flex-direction:column;gap:10px;">
      <input type="text" id="chCName" required maxlength="100" placeholder="Votre nom / Name" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="email" id="chCEmail" required maxlength="150" placeholder="Votre email / Your email" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="text" id="chCOrg" maxlength="120" placeholder="Laboratoire / Organisation (optionnel)" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <select id="chCSubject" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
        <option value="Lab / Academic Collaboration">Laboratoire / Recherche scientifique</option>
        <option value="Mining / Node Support">Minage / Opérateur de nœud</option>
        <option value="Exchange / Partnership">Exchange / Partenariat</option>
        <option value="Bug / Security">Bug / Sécurité</option>
        <option value="Other">Autre / Other</option>
      </select>
      <input type="text" id="chCHp" autocomplete="off" tabindex="-1" style="display:none;" aria-hidden="true">
      <textarea id="chCMsg" required rows="4" maxlength="3000" placeholder="Votre message..." style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;resize:vertical;"></textarea>
      <div id="chCStatus" style="font-size:13px;min-height:18px;"></div>
      <button type="submit" id="chCBtn" style="background:linear-gradient(90deg,#06b6d4,#10b981);color:#04111d;font-weight:700;border:none;border-radius:10px;padding:11px 16px;font-size:14px;cursor:pointer;">Envoyer / Send Message</button>
    </form>
  </div>
</div>
<script>
function openChContact(e){if(e)e.preventDefault();var m=document.getElementById('chContactModal');if(m)m.style.display='flex';}
function closeChContact(){var m=document.getElementById('chContactModal');if(m)m.style.display='none';}
async function submitChContact(e){
  e.preventDefault();
  var btn=document.getElementById('chCBtn'), st=document.getElementById('chCStatus');
  btn.disabled=true; st.style.color='#38bdf8'; st.textContent='Envoi en cours...';
  try{
    var r=await fetch('/api/contact',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({
      name:document.getElementById('chCName').value.trim(),
      email:document.getElementById('chCEmail').value.trim(),
      organization:(document.getElementById('chCOrg')?document.getElementById('chCOrg').value.trim():''),
      subject:document.getElementById('chCSubject').value,
      message:document.getElementById('chCMsg').value.trim(),
      website:document.getElementById('chCHp').value
    })});
    var d=await r.json();
    if(r.ok && d.ok){
      st.style.color='#34d399'; st.textContent='Message envoyé avec succès ! Nous vous répondrons rapidement.';
      document.getElementById('chContactForm').reset();
      setTimeout(closeChContact, 1800);
    }else{
      st.style.color='#f87171'; st.textContent=d.error||'Erreur lors de l envoi.';
    }
  }catch(_){st.style.color='#f87171'; st.textContent='Erreur réseau, réessayez.';}
  btn.disabled=false;
}
</script>
<script src="/i18n.js"></script>
<script>
(function(){
  window.chFmtHash = function(h){
    h = Number(h||0);
    if(!isFinite(h) || h<=0) return '0 mol/s';
    if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
    if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
    if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
    return Math.round(h)+' mol/s';
  };
  window.chShort = function(s, a, b){
    if(!s) return '—'; s = String(s);
    a = a||10; b = b||6;
    return s.length <= a+b+3 ? s : s.slice(0,a)+'…'+s.slice(-b);
  };
  window.chAgo = function(ts){
    if(!ts) return '—';
    const d = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
    if(d < 60) return d+'s';
    if(d < 3600) return Math.floor(d/60)+'m '+ (d%60)+'s';
    if(d < 86400) return Math.floor(d/3600)+'h';
    return Math.floor(d/86400)+'j';
  };
  window.chCopy = function(txt, btn){
    navigator.clipboard.writeText(txt).then(function(){
      if(!btn) return;
      const old = btn.textContent; btn.textContent = 'Copié ✓';
      setTimeout(function(){ btn.textContent = old; }, 1400);
    });
  };
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el = document.getElementById('chNavHeight');
    if(el && d && d.height != null) el.textContent = 'Testnet #' + Number(d.height).toLocaleString();
  }).catch(()=>{});

  // 100% Complete Bidirectional FR <-> EN Switcher (instant, zero-freeze, covers static + dynamic + placeholders)
  const CH_FR_TO_EN = {
    // Nav & Footer
    "Accueil":"Home","Minage":"Mining","Blocs":"Blocks","Explorateur":"Explorer","Science":"Science","Wallet":"Wallet",
    "Commencer à miner":"Start Mining","Explorer les Résultats Scientifiques":"Explore Scientific Results",
    "Blocs Minés":"Mined Blocks","Explorateur Blockchain":"Blockchain Explorer","Web Wallet Non-Custodial":"Non-Custodial Web Wallet",
    "Science & Données":"Science & Data","Export Multi-SDF 3D":"Multi-SDF 3D Export","Bundle FAIR JSON":"FAIR JSON Bundle",
    "API Publique (/api/info)":"Public API (/api/info)","Communauté & Contact":"Community & Contact",
    "Discord Officiel":"Official Discord","GitHub & Documentation":"GitHub & Documentation",
    "Téléchargements Binaires":"Binary Downloads","Contact & Support":"Contact & Support",
    // Home (/)
    "Comment fonctionne le Proof-of-Useful-Work CuraHash":"How CuraHash Proof-of-Useful-Work Works",
    "Puissance de calcul distribuée":"Distributed Computing Power",
    "Les mineurs GPU et CPU rejoignent le réseau en mode SOLO ou PPLNS directement sur n'importe quel nœud complet, sans infrastructure centralisée.":"GPU and CPU miners join the network in SOLO or PPLNS mode directly on any full node, without centralized pool infrastructure.",
    "Docking moléculaire déterministe":"Deterministic Molecular Docking",
    "Chaque hash évalue des ligands contre 10 cibles biologiques PDB réelles (MolHash-V3), puis les meilleurs candidats sont recertifiés en 3D par AutoDock Vina 1.2.7 et RDKit.":"Every hash evaluates ligands against 10 real RCSB PDB biological targets (MolHash-V3), then top candidates are independently recertified in 3D by AutoDock Vina 1.2.7 and RDKit.",
    "Résultats ouverts et vérifiables":"Open & Verifiable Results",
    "Les molécules candidates, scores d'affinité, filtres médicinaux (PAINS, Brenk, Lipinski) et structures 3D (.SDF / FAIR JSON) sont publiés librement pour la recherche.":"Candidate molecules, binding affinity scores, medicinal chemistry filters (PAINS, Brenk, Lipinski) and 3D structures (.SDF / FAIR JSON) are openly published for research.",
    "Derniers Blocs Validés":"Latest Validated Blocks","Tous les blocs →":"All blocks →",
    "Candidats Moléculaires 3D (Vina 1.2.7)":"3D Molecular Candidates (Vina 1.2.7)","Ouvrir en 3D →":"Open in 3D →",
    "Explorateur 3D →":"3D Explorer →","10 CURA / bloc":"10 CURA / block","Rigs GPU / CPU":"GPU / CPU Rigs",
    "Chargement de la structure 3D certifiée…":"Loading certified 3D structure…",
    "Mineur / Pool":"Miner / Pool","Cible":"Target","Affinité":"Affinity","Âge":"Age","Cible PDB":"PDB Target",
    "Famille":"Family","Score Vina":"Vina Score","Statut":"Status","Certifiée":"Certified","Analysée":"Analyzed",
    // Pool (/pool)
    "Nœud complet & pool intégrée · PPLNS (frais 2 % Pot de Listing) & SOLO simultané · Sans serveur central":"Full node & built-in pool · Simultaneous PPLNS (2% Listing Treasury fee) & SOLO · Zero central server",
    "Mes Stats":"My Stats","Hashrate Réseau":"Network Hashrate","Hashrate Pool":"Pool Hashrate",
    "Mineurs / Workers":"Miners / Workers","Connectés en direct":"Connected live","Difficulté Réseau":"Network Difficulty",
    "Blocs PPLNS":"PPLNS Blocks","Blocs SOLO":"SOLO Blocks","Récompense / Temps":"Reward / Block Time",
    "Cible ~60 s":"Target ~60 s","Pot de Listing (2 %)":"Listing Treasury (2%)",
    "Fin du Testnet & Mainnet :":"Testnet End & Mainnet:",
    "20 000 blocs ou 27 janvier 2027 · 1 % Mainnet (210 000 CURA) distribués au prorata · Snapshot annoncé 72 h avant":"20,000 blocks or January 27, 2027 · 1% Mainnet (210,000 CURA) distributed pro-rata · Snapshot announced 72h in advance",
    "Évolution du Hashrate":"Hashrate Evolution","Données réelles":"Real live data","Difficulté":"Difficulty","7J":"7D",
    "Production de Blocs (PPLNS vs SOLO)":"Block Production (PPLNS vs SOLO)","25 derniers blocs · Intervalles & mode":"Last 25 blocks · Intervals & mode",
    "Minage PPLNS (Recommandé)":"PPLNS Mining (Recommended)","Fenêtre 500 shares · Frais 2 %":"500-share window · 2% fee",
    "Paiements proportionnels directs dans la coinbase de chaque bloc PPLNS trouvé.":"Direct proportional payouts in the coinbase of every PPLNS block found.",
    "Minage SOLO Direct":"Direct SOLO Mining","100 % du bloc · 0 % frais":"100% of block · 0% fee",
    "Info Réseau :":"Network Notice:",
    "le minage":"SOLO mining","va prochainement passer":"will soon transition to","en local sur votre propre PC":"local mode on your own PC",
    "(via votre propre":"(via your own","connecté en P2P) afin de renforcer et décentraliser le réseau CuraHash.":"connected over P2P) to strengthen and decentralize the CuraHash network.",
    "Minez en SOLO directement sur votre nœud local (":"Mine SOLO directly on your local node (",
    "Binaires officiels (Linux x86_64 CUDA/OpenCL/CPU) :":"Official binaries (Linux x86_64 CUDA/OpenCL/CPU):",
    "· Port P2P":"· P2P Port","Télécharger cura-miner (.tar.gz)":"Download cura-miner (.tar.gz)","Télécharger cura-node (GitHub) ↗":"Download cura-node (GitHub) ↗",
    "Workers Connectés":"Connected Workers","Worker ↕":"Worker ↕","Adresse ↕":"Address ↕","Mode":"Mode",
    "Hashrate ↕":"Hashrate ↕","Diff Share":"Share Diff","Shares OK / Rej ↕":"Shares OK / Rej ↕","Dernière activité":"Last seen",
    "Réseau (SOLO)":"Network (SOLO)","À jour":"Up to date","⚠ MAJ requise":"⚠ Update needed",
    "Historique des Blocs & Récompenses":"Block & Reward History","Bloc":"Block","Mineur":"Miner","Récompense":"Reward",
    "Copier":"Copy","Aucun worker actif.":"No active workers.","Collecte des mesures réelles en cours…":"Collecting live measurements…",
    "Collecte de la difficulté…":"Collecting difficulty data…",
    // Miner (/miner)
    "Statistiques Mineur":"Miner Statistics","Saisis ton adresse cura1… ci-dessous":"Enter your cura1… address below",
    "Afficher":"Show","⚠ Mise à jour du mineur recommandée":"⚠ Miner update recommended",
    "Un de vos workers a un taux de shares rejetés élevé (ancienne version de":"One of your workers has a high rejected share rate (outdated version of",
    "). Téléchargez la dernière archive (":"). Download the latest archive (",
    ") pour passer à":") to reach","0 % de rejet":"0% rejects","Télécharger la MAJ (.tar.gz)":"Download Update (.tar.gz)",
    "Solde Confirmé":"Confirmed Balance","Part Testnet —":"Testnet Share —","Hashrate Personnel":"Personal Hashrate",
    "Part PPLNS (500)":"PPLNS Share (500)","Est. / bloc PPLNS":"Est. / PPLNS block","Shares Acceptés":"Accepted Shares",
    "Mes Workers":"My Workers","← Retour à la Pool":"← Back to Pool","Shares OK / Rej":"Shares OK / Rej","Dernier vu":"Last seen",
    "En ligne":"Online","Hors ligne":"Offline","Paiements & Blocs Récents":"Recent Payouts & Blocks",
    "Type":"Type","Montant":"Amount","Date":"Date","En attente d'une adresse…":"Waiting for an address…",
    "Aucun worker enregistré pour cette adresse.":"No workers recorded for this address.",
    "Aucun paiement récent enregistré.":"No recent payouts recorded.",
    // Blocks & Explorer
    "Historique des blocs validés avec méthode (PPLNS / SOLO) et preuve scientifique associée":"History of validated blocks with method (PPLNS / SOLO) and associated scientific proof",
    "Rechercher":"Search","Total Blocs":"Total Blocks","Depuis #1":"Since #1","Récompense Bloc":"Block Reward",
    "Tous":"All","Clique sur un bloc pour voir sa fiche complète & sa Preuve Scientifique":"Click any block to inspect its full record & Scientific Proof",
    "Hauteur":"Height","Hash":"Hash","Méthode":"Method","← Précédent":"← Prev","Suivant →":"Next →","Précédent":"Prev",
    "Fermer ✕":"Close ✕","Exporter CSV":"Export CSV","Hash complet":"Full Hash","Bloc précédent":"Previous Block",
    "Transactions":"Transactions","Formule / Ligand":"Formula / Ligand","Score d'affinité":"Affinity Score",
    "Algorithme":"Algorithm","MolHash-V3 (68.7B) · déterministe bit-à-bit":"MolHash-V3 (68.7B) · bit-exact deterministic",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer",
    "Recherche instantanée par adresse (":"Instant lookup by address (",
    "), hash de transaction, hash de bloc ou hauteur":"), transaction hash, block hash, or height",
    "Hauteur de Chaîne":"Chain Height","Blocs confirmés":"Confirmed blocks","En attente":"Pending",
    "Derniers Blocs":"Latest Blocks","Vue complète →":"Full view →","Activité & Transactions Récentes":"Recent Activity & Transactions",
    "Adresse":"Address","Ouvrir":"Open","Aucune transaction.":"No transactions.","Fiche Adresse":"Address Record",
    "Stats Mineur →":"Miner Stats →","Fiche Transaction":"Transaction Record","Expéditeur":"Sender","Destinataire":"Recipient",
    "Frais":"Fee","Statut / Bloc":"Status / Block","Bloc introuvable.":"Block not found.","Transaction introuvable.":"Transaction not found.",
    // Science (/science)
    "Criblage déterministe MolHash-V3 · Recertification 3D AutoDock Vina 1.2.7 + filtres médicinaux RDKit (PAINS, Brenk, Lipinski, Veber)":"Deterministic MolHash-V3 screening · AutoDock Vina 1.2.7 3D recertification + RDKit medicinal filters (PAINS, Brenk, Lipinski, Veber)",
    "Export CSV":"Export CSV","Cadre Méthodologique & Transparence":"Methodological Framework & Transparency",
    "Les scores AutoDock Vina 1.2.7 et les métriques de criblage sont des":"AutoDock Vina 1.2.7 scores and screening metrics are",
    "prédictions informatiques":"computational predictions",
    "de priorisation de candidats ; ils ne prouvent pas une efficacité clinique et nécessitent des validations expérimentales en laboratoire (":"for candidate prioritization; they do not prove clinical efficacy and require experimental laboratory validation (",
    "Cibles PDB":"PDB Targets","Certifiées Vina":"Vina Certified","Analysées 3D":"3D Analyzed",
    "Blocs Scientifiques":"Scientific Blocks","Candidats on-chain":"On-chain candidates","Meilleur Score Vina":"Best Vina Score",
    "Plus négatif = plus fort":"More negative = stronger",
    "Sélectionne une molécule dans le catalogue ci-dessous pour inspecter sa structure 3D (.SDF)":"Select any molecule in the catalog below to inspect its 3D structure (.SDF)",
    "Visualiseur 3D WebGL (3Dmol.js · Protéine PDB + Ligand)":"WebGL 3D Viewer (3Dmol.js · PDB Protein + Ligand)",
    "Protéine PDB: OFF":"PDB Protein: OFF","Protéine PDB: ON":"PDB Protein: ON","Rotation":"Spin",
    "Détails & Contexte de Docking":"Docking Details & Context","Clique sur une ligne du catalogue":"Click a row in the catalog",
    "Citation BibTeX :":"BibTeX Citation:","Catalogue Moléculaire (Clique sur une ligne pour la voir en 3D)":"Molecular Catalog (Click any row to inspect in 3D)",
    "Toutes":"All","Certifiées uniquement":"Certified only","Famille & SMILES":"Family & SMILES",
    "Filtres Médicinaux":"Medicinal Filters","Exports":"Exports","Voir 3D":"View 3D",
    "10 Cibles Thérapeutiques PDB":"10 Therapeutic PDB Targets","Rotation déterministe sur chaque bloc CuraHash":"Deterministic rotation on every CuraHash block",
    "Scientific Evidence — Méthodologie, Cibles PDB & Reproductibilité":"Scientific Evidence — Methodology, PDB Targets & Reproducibility",
    "PROTOCOLE & LOGICIELS":"PROTOCOL & SOFTWARE","Pipeline déterministe vérifiable":"Verifiable Deterministic Pipeline",
    "1. Criblage déterministe":"1. Deterministic screening","MolHash-V3 (68,7 Md combinaisons)":"MolHash-V3 (68.7B combinations)",
    "lié au consensus PoUW.":"bound to PoUW consensus.","2. Conformères 3D & filtres médicinaux":"2. 3D conformers & medicinal filters",
    "3. Recertification 3D indépendante par":"3. Independent 3D recertification with",
    "sur les structures cristallographiques RCSB PDB officielles.":"against official RCSB PDB crystal structures.",
    "VALIDATION STATISTIQUE & LIMITES":"STATISTICAL VALIDATION & LIMITS","Contexte ChEMBL & contrôle négatif":"ChEMBL Context & Negative Control",
    "Les benchmarks internes contre des composés actifs ChEMBL et leurres physico-chimiques (":"Internal benchmarks against ChEMBL active compounds and physicochemical decoys (",
    ") servent uniquement à calibrer la fonction de score. Un":") are used solely to calibrate the scoring function. A",
    "ROC-AUC élevé sur un petit échantillon ciblé":"high ROC-AUC on a small targeted calibration set",
    "reflète une séparation sur ce jeu de calibration,":"reflects separation on that calibration set,",
    "pas une généralisation universelle ni une preuve clinique":"not universal generalization or clinical proof",
    ". Toute molécule candidate reste un résultat":". Every candidate molecule remains an",
    "devant être synthétisé et testé en laboratoire (":"requiring chemical synthesis and laboratory testing (",
    "Structure Cristallographique (RCSB PDB)":"Crystal Structure (RCSB PDB)","Fichier 3D Local":"Local 3D File","Source Officielle":"Official Source",
    "Ribosome 50S / cible antibactérienne":"50S Ribosome / antibacterial target",
    "Protéase NS2B-NS3 (Flavivirus / Dengue)":"NS2B-NS3 Protease (Flavivirus / Dengue)",
    "Enzyme cible antimicrobienne (RCSB 3IUT)":"Antimicrobial target enzyme (RCSB 3IUT)",
    "Cible bactérienne à haute priorité (RCSB 3QGT)":"High-priority bacterial target (RCSB 3QGT)",
    "Cible enzymatique pathogène (RCSB 3UE3)":"Pathogen enzymatic target (RCSB 3UE3)",
    "Cible structurale validée (RCSB 3UHM)":"Validated structural target (RCSB 3UHM)",
    "Cible protéique antibactérienne (RCSB 4K4O)":"Antibacterial protein target (RCSB 4K4O)",
    "(Tuberculose)":"(Tuberculosis)",
    "Cible protéique validée (RCSB 5E1L)":"Validated protein target (RCSB 5E1L)",
    "Protéase principale Mpro (SARS-CoV-2)":"Main Protease Mpro (SARS-CoV-2)",
    "Propriétés":"Properties","Filtres RDKit":"RDKit Filters","Logiciels":"Software","Données 3D":"3D Data",".PDB Protéine":".PDB Protein",
    "Meilleure affinité":"Best affinity","Candidats":"Candidates","Score Vina 1.2.7":"Vina 1.2.7 Score"
  };
  const CH_EN_TO_FR = {
    "Turning Computing Power Into Scientific Discovery.":"Transformer la Puissance de Calcul en Découverte Scientifique.",
    "CuraHash is a decentralized scientific computing network transforming distributed GPU power into verifiable molecular research.":"CuraHash est un réseau de calcul scientifique décentralisé qui transforme la puissance GPU distribuée en recherche moléculaire vérifiable.",
    "Start Mining":"Commencer à miner","Explore Scientific Results":"Explorer les Résultats Scientifiques",
    "Network Hashrate":"Hashrate Réseau","Active Miners":"Mineurs Actifs","Active Workers":"Workers Actifs",
    "Blocks Mined":"Blocs Minés","Docking Certified":"Docking Certifié","Total Rewards":"Récompenses Totales",
    "Mining Operations Dashboard":"Tableau de Bord Opérations Minage",
    "Scientific Research Explorer":"Explorateur de Recherche Scientifique",
    "In-silico computational research · Not clinically validated medicines":"Recherche informatique in silico · Ne constitue pas un médicament validé cliniquement",
    "Loading…":"Chargement…","No data":"Aucune donnée"
  };
  const CH_PH_EN = {
    "Filtrer adresse ou worker…":"Filter address or worker…",
    "Suivre mon adresse cura1… (page dédiée)":"Track my cura1… address (dedicated page)",
    "Adresse cura1..., hash TX, hash de bloc ou hauteur (ex: 120)…":"cura1... address, TX hash, block hash, or height (e.g. 120)…",
    "Filtrer PDB, famille ou SMILES…":"Filter PDB, family, or SMILES…",
    "Rechercher par hauteur (#120) ou hash…":"Search by height (#120) or hash…"
  };
  function chTranslateDynamic(txt, lang){
    if(lang === 'en'){
      return txt
        .replace(/Bloc #/g, 'Block #')
        .replace(/Dernier #/g, 'Latest #')
        .replace(/ shares acceptés/g, ' shares accepted')
        .replace(/ nœuds P2P/g, ' P2P nodes')
        .replace(/Moy\. (\d+) s \/ bloc/g, 'Avg. $1 s / block')
        .replace(/il y a (\d+ [smhj])/g, '$1 ago')
        .replace(/Rejets : /g, 'Rejected: ')
        .replace(/ en ligne \/ (\d+) worker\(s\)/g, ' online / $1 worker(s)')
        .replace(/Part Mainnet ≈ /g, 'Mainnet Share ≈ ')
        .replace(/Part Testnet au prorata/g, 'Pro-rata Testnet share')
        .replace(/\/ 20 000 blocs/g, '/ 20,000 blocks')
        .replace(/ points réels · Pic /g, ' real points · Peak ')
        .replace(/Évolution Difficulté LWMA \(/g, 'LWMA Difficulty Evolution (')
        .replace(/ blocs · Pic /g, ' blocks · Peak ')
        .replace(/\/ bloc PPLNS/g, '/ PPLNS block');
    }
    return txt;
  }
  const CH_ORIG = new WeakMap();
  const CH_LAST = new WeakMap();
  const CH_PH_ORIG = new WeakMap();
  function applyChLang(lang){
    document.documentElement.lang = lang;
    localStorage.setItem('cura_lang', lang);
    document.querySelectorAll('.ch-lang-btn').forEach(b=> b.classList.toggle('active', b.getAttribute('data-lang')===lang));
    const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    let n;
    while((n = w.nextNode())){
      if(!n.parentElement || /^(SCRIPT|STYLE|TEXTAREA|INPUT)$/.test(n.parentElement.tagName)) continue;
      const cur = n.nodeValue;
      if(!CH_ORIG.has(n) || (CH_LAST.has(n) && cur !== CH_LAST.get(n))) CH_ORIG.set(n, cur);
      const orig = CH_ORIG.get(n);
      const trimmed = orig.trim();
      let target;
      if(lang === 'fr'){
        const mapped = CH_EN_TO_FR[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : orig;
      } else {
        const mapped = CH_FR_TO_EN[trimmed];
        target = mapped ? orig.replace(trimmed, mapped) : chTranslateDynamic(orig, 'en');
      }
      if(n.nodeValue !== target) n.nodeValue = target;
      CH_LAST.set(n, target);
    }
    document.querySelectorAll('input[placeholder]').forEach(inp=>{
      if(!CH_PH_ORIG.has(inp)) CH_PH_ORIG.set(inp, inp.placeholder);
      const orig = CH_PH_ORIG.get(inp);
      inp.placeholder = lang === 'en' ? (CH_PH_EN[orig] || orig) : orig;
    });
  }
  window.__chSetLang = applyChLang;
  const initLang = localStorage.getItem('cura_lang') || 'fr';
  setTimeout(()=>applyChLang(initLang), 100);
  setInterval(()=>{
    const l = localStorage.getItem('cura_lang') || 'fr';
    if(l === 'en') applyChLang('en');
  }, 2500);

  // Zero-dependency, 100% CSP-safe interactive 3D MOL/SDF Molecular Renderer (real 3D X/Y/Z atoms + bonds)
  window.chMol3D = function(container, sdfText, opts){
    opts = opts || {};
    const lines = String(sdfText||'').split(String.fromCharCode(10));
    if(lines.length < 5) return null;
    const counts = lines[3] || '';
    const nAtoms = parseInt(counts.slice(0,3).trim(), 10) || 0;
    const nBonds = parseInt(counts.slice(3,6).trim(), 10) || 0;
    if(!nAtoms) return null;
    const rawAtoms = [], rawBonds = [], countsEl = {};
    for(let i=0;i<nAtoms;i++){
      const L = lines[4+i] || '';
      const x = parseFloat(L.slice(0,10)), y = parseFloat(L.slice(10,20)), z = parseFloat(L.slice(20,30));
      const el = (L.slice(31,34).trim() || 'C').toUpperCase();
      if(!isFinite(x)) continue;
      countsEl[el] = (countsEl[el]||0) + 1;
      rawAtoms.push({x,y,z,el});
    }
    if(!rawAtoms.length) return null;
    for(let i=0;i<nBonds;i++){
      const L = lines[4+nAtoms+i] || '';
      const a = (parseInt(L.slice(0,3).trim(),10)||0)-1;
      const b = (parseInt(L.slice(3,6).trim(),10)||0)-1;
      const ord = parseInt(L.slice(6,9).trim(),10)||1;
      if(a>=0 && b>=0 && a<rawAtoms.length && b<rawAtoms.length) rawBonds.push({a,b,ord});
    }
    // Hide hydrogens by default (standard medicinal chemistry 3D view: PyMOL/ChimeraX) so each scaffold's rings & heteroatoms stand out clearly
    const mapIdx = new Array(rawAtoms.length).fill(-1);
    const atoms = [], bonds = [];
    let cx=0, cy=0, cz=0;
    rawAtoms.forEach((a,idx)=>{
      if(a.el === 'H') return;
      mapIdx[idx] = atoms.length;
      atoms.push({x:a.x, y:a.y, z:a.z, el:a.el});
      cx+=a.x; cy+=a.y; cz+=a.z;
    });
    if(!atoms.length) return null;
    cx/=atoms.length; cy/=atoms.length; cz/=atoms.length;
    let maxR = 1;
    atoms.forEach(a=>{ a.x-=cx; a.y-=cy; a.z-=cz; const r=Math.hypot(a.x,a.y,a.z); if(r>maxR) maxR=r; });
    rawBonds.forEach(b=>{
      const na = mapIdx[b.a], nb = mapIdx[b.b];
      if(na>=0 && nb>=0) bonds.push({a:na, b:nb, ord:b.ord});
    });
    const orderEl = ['C','H','N','O','F','CL','BR','S','P'];
    const formula = orderEl.filter(e=>countsEl[e]).map(e => (e.length>1?e[0]+e.slice(1).toLowerCase():e) + (countsEl[e]>1?countsEl[e]:'')).join('');
    const hudTxt = `${formula} · ${atoms.length} atomes lourds · ${bonds.length} liaisons (H masqués)`;
    const COL = {C:'#35D9E8', N:'#3185FF', O:'#EF4444', S:'#F59E0B', F:'#32D583', CL:'#32D583', BR:'#A78BFA', P:'#F97316', H:'#94A3B8'};
    const RAD = {C:0.42, N:0.40, O:0.39, S:0.48, F:0.36, CL:0.46, H:0.24};
    container.innerHTML = '';
    const cv = document.createElement('canvas');
    cv.style.cssText = 'width:100%;height:100%;display:block;cursor:grab';
    container.appendChild(cv);
    const ctx = cv.getContext('2d');
    let rx = 0.35, ry = 0.4, zoom = 1.0, spin = opts.spin !== false, style = opts.style || 'stick';
    let drag = false, lx = 0, ly = 0, raf = 0;

    cv.onpointerdown = e => { drag = true; lx = e.clientX; ly = e.clientY; cv.style.cursor='grabbing'; cv.setPointerCapture(e.pointerId); };
    cv.onpointerup = () => { drag = false; cv.style.cursor='grab'; };
    cv.onpointermove = e => { if(!drag) return; ry += (e.clientX-lx)*0.01; rx += (e.clientY-ly)*0.01; lx=e.clientX; ly=e.clientY; };
    cv.onwheel = e => { e.preventDefault(); zoom = Math.max(0.55, Math.min(2.2, zoom * (e.deltaY>0 ? 0.92 : 1.08))); };

    function frame(){
      const dpr = window.devicePixelRatio || 1;
      const w = container.clientWidth || 420, h = container.clientHeight || 340;
      if(cv.width !== Math.round(w*dpr) || cv.height !== Math.round(h*dpr)){ cv.width = Math.round(w*dpr); cv.height = Math.round(h*dpr); }
      ctx.setTransform(dpr,0,0,dpr,0,0);
      const bg = ctx.createRadialGradient(w*0.5,h*0.45,10,w*0.5,h*0.5,Math.max(w,h)*0.65);
      bg.addColorStop(0,'#122238'); bg.addColorStop(1,'#080D18');
      ctx.fillStyle = bg; ctx.fillRect(0,0,w,h);

      if(spin && !drag) ry += 0.008;
      const sx = Math.sin(rx), cxr = Math.cos(rx), sy = Math.sin(ry), cyr = Math.cos(ry);
      const scale = (Math.min(w,h) * 0.37 / maxR) * zoom;
      const proj = atoms.map(a=>{
        const x1 = a.x*cyr + a.z*sy, z1 = -a.x*sy + a.z*cyr;
        const y2 = a.y*cxr - z1*sx, z2 = a.y*sx + z1*cxr;
        const p = 1 / (1 - z2/(maxR*4.5));
        return {x: w/2 + x1*scale*p, y: h/2 - y2*scale*p, z: z2, p, el: a.el};
      });

      const items = [];
      bonds.forEach(b=> items.push({t:'b', z:(proj[b.a].z+proj[b.b].z)/2, b}));
      proj.forEach((p,i)=> items.push({t:'a', z:p.z, p, i}));
      items.sort((u,v)=> u.z - v.z);

      items.forEach(it=>{
        if(it.t==='b'){
          const p1 = proj[it.b.a], p2 = proj[it.b.b];
          const dx = p2.x-p1.x, dy = p2.y-p1.y, len = Math.hypot(dx,dy)||1;
          const nx = -dy/len*2.3, ny = dx/len*2.3;
          ctx.strokeStyle = style==='surface' ? 'rgba(139,155,178,0.45)' : 'rgba(148,163,184,0.72)';
          ctx.lineWidth = Math.max(1.5, 2.8 * ((p1.p+p2.p)/2));
          ctx.lineCap = 'round';
          if(it.b.ord === 2){
            ctx.beginPath(); ctx.moveTo(p1.x+nx,p1.y+ny); ctx.lineTo(p2.x+nx,p2.y+ny); ctx.stroke();
            ctx.beginPath(); ctx.moveTo(p1.x-nx,p1.y-ny); ctx.lineTo(p2.x-nx,p2.y-ny); ctx.stroke();
          } else {
            ctx.beginPath(); ctx.moveTo(p1.x,p1.y); ctx.lineTo(p2.x,p2.y); ctx.stroke();
          }
        } else {
          const p = it.p, col = COL[p.el] || '#35D9E8';
          const baseR = (RAD[p.el] || 0.4) * scale * p.p * (style==='surface' ? 1.85 : 0.72);
          if(style==='surface'){
            ctx.fillStyle = col + '26';
            ctx.beginPath(); ctx.arc(p.x, p.y, baseR, 0, Math.PI*2); ctx.fill();
            ctx.strokeStyle = col + '55'; ctx.lineWidth = 1; ctx.stroke();
          } else {
            const g = ctx.createRadialGradient(p.x-baseR*0.32, p.y-baseR*0.32, baseR*0.1, p.x, p.y, baseR);
            g.addColorStop(0, '#FFFFFF'); g.addColorStop(0.28, col); g.addColorStop(1, '#081222');
            ctx.fillStyle = g;
            ctx.beginPath(); ctx.arc(p.x, p.y, Math.max(3, baseR), 0, Math.PI*2); ctx.fill();
            if(p.el !== 'C' && baseR > 5.5){
              ctx.fillStyle = '#FFFFFF';
              ctx.font = '700 ' + Math.round(Math.min(11, baseR*1.1)) + 'px monospace';
              ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
              ctx.fillText(p.el, p.x, p.y + 0.5);
            }
          }
        }
      });
      ctx.fillStyle = 'rgba(139,155,178,0.85)';
      ctx.font = '11px monospace';
      ctx.textAlign = 'left'; ctx.textBaseline = 'top';
      ctx.fillText(hudTxt, 12, 10);
      raf = requestAnimationFrame(frame);
    }
    frame();
    return {
      setStyle: s => { style = s; },
      toggleSpin: () => { spin = !spin; },
      reset: () => { rx = 0.35; ry = 0.4; zoom = 1.0; },
      destroy: () => cancelAnimationFrame(raf)
    };
  };
})();
</script>
<script>
let allMols = [], scFilter = 'all', sciViewer = null, sciSpin = true, sciCurStyle = 'ballstick', showProt = false;
let curSdfTxt = '', curPdbTxt = '';
const pdbCache = {};

function setScFilter(f, btn){
  scFilter = f;
  document.querySelectorAll('#scTabs .ch-tab').forEach(b=>b.classList.remove('active'));
  if(btn) btn.classList.add('active');
  renderMols();
}

function apply3dStyle(){
  if(!sciViewer || typeof $3Dmol === 'undefined') return;
  sciViewer.removeAllSurfaces();
  const hasProt = showProt && curPdbTxt;
  if(hasProt){
    const pm = sciViewer.getModel(0);
    if(pm){
      if(sciCurStyle === 'surface'){
        pm.setStyle({}, {cartoon: {color: '#2B5B9E', opacity: 0.35}});
        sciViewer.addSurface($3Dmol.SurfaceType.VDW, {opacity: 0.22, color: '#3185FF'}, {model: 0});
      } else {
        pm.setStyle({}, {cartoon: {color: '#3185FF', opacity: 0.55}});
      }
    }
  }
  const lm = sciViewer.getModel(hasProt ? 1 : 0);
  if(lm){
    lm.setStyle({elem:'H'}, {});
    if(sciCurStyle === 'stick'){
      lm.setStyle({not:{elem:'H'}}, {stick: {radius: 0.20, colorscheme: 'cyanCarbon'}});
    } else if(sciCurStyle === 'sphere'){
      lm.setStyle({not:{elem:'H'}}, {sphere: {scale: 0.75, colorscheme: 'cyanCarbon'}});
    } else if(sciCurStyle === 'surface'){
      lm.setStyle({not:{elem:'H'}}, {stick: {radius: 0.18, colorscheme: 'cyanCarbon'}});
      sciViewer.addSurface($3Dmol.SurfaceType.VDW, {opacity: 0.36, color: '#35D9E8'}, {model: hasProt ? 1 : 0});
    } else {
      lm.setStyle({not:{elem:'H'}}, {stick: {radius: 0.18, colorscheme: 'cyanCarbon'}, sphere: {scale: 0.30, colorscheme: 'cyanCarbon'}});
    }
  }
  sciViewer.render();
}

function renderSci3D(){
  const el = document.getElementById('sci3d');
  if(!curSdfTxt) return;
  if(typeof $3Dmol !== 'undefined'){
    el.innerHTML = '';
    sciViewer = $3Dmol.createViewer(el, {backgroundColor: '#0A1220'});
    if(showProt && curPdbTxt) sciViewer.addModel(curPdbTxt, 'pdb');
    sciViewer.addModel(curSdfTxt, 'sdf');
    apply3dStyle();
    sciViewer.zoomTo(showProt && curPdbTxt ? {model: 1} : {});
    sciViewer.zoom(showProt && curPdbTxt ? 0.65 : 1.05);
    sciViewer.render();
    sciViewer.spin(sciSpin ? 'y' : false, 0.45);
  } else {
    if(sciViewer && sciViewer.destroy) sciViewer.destroy();
    sciViewer = window.chMol3D(el, curSdfTxt, {spin: sciSpin, style: sciCurStyle === 'surface' ? 'surface' : 'stick'});
  }
}

function set3dStyle(st){
  sciCurStyle = st;
  if(typeof $3Dmol !== 'undefined' && sciViewer) apply3dStyle();
  else if(sciViewer && sciViewer.setStyle) sciViewer.setStyle(st==='surface'?'surface':'stick');
}
function toggleProtein(){
  showProt = !showProt;
  const b = document.getElementById('btnProtToggle');
  if(b) b.textContent = 'Protéine PDB: ' + (showProt ? 'ON' : 'OFF');
  renderSci3D();
}
function toggleSpin(){
  sciSpin = !sciSpin;
  if(typeof $3Dmol !== 'undefined' && sciViewer) sciViewer.spin(sciSpin ? 'y' : false, 0.45);
  else if(sciViewer && sciViewer.toggleSpin) sciViewer.toggleSpin();
}
function reset3d(){
  if(typeof $3Dmol !== 'undefined' && sciViewer){ sciViewer.zoomTo(); sciViewer.render(); }
  else if(sciViewer && sciViewer.reset) sciViewer.reset();
}


function renderValSteps(status){
  const order = ['GENERATED','DOCKED','COMPUTATIONALLY_VALIDATED','EXPERIMENTALLY_VALIDATED'];
  const labels = {
    GENERATED: '1. GENERATED',
    DOCKED: '2. DOCKED',
    COMPUTATIONALLY_VALIDATED: '3. COMPUTATIONALLY_VALIDATED',
    EXPERIMENTALLY_VALIDATED: '4. EXPERIMENTALLY_VALIDATED'
  };
  const subs = {
    GENERATED: 'MolHash-V3 déterministe',
    DOCKED: 'AutoDock Vina 1.2.7 (3D)',
    COMPUTATIONALLY_VALIDATED: 'Contrôle RMSD + multi-seed + Vinardo',
    EXPERIMENTALLY_VALIDATED: 'Essai wet-lab IC50 (jamais in silico)'
  };
  const curIdx = Math.min(2, Math.max(1, order.indexOf(status)));
  document.getElementById('valSteps').innerHTML = order.map((k, i) => {
    const done = (k !== 'EXPERIMENTALLY_VALIDATED') && (i <= curIdx);
    const bg = done ? 'rgba(50,213,131,.12)' : 'rgba(148,163,184,.07)';
    const bd = done ? 'rgba(50,213,131,.45)' : 'rgba(148,163,184,.22)';
    const col = done ? 'var(--green)' : 'var(--muted)';
    const mark = done ? '✓ ' : '○ ';
    return `<div style="padding:10px 12px;border-radius:10px;border:1px solid ${bd};background:${bg}"><div class="mono small" style="color:${col};font-weight:700">${mark}${labels[k]}</div><div class="small muted" style="margin-top:3px">${subs[k]}</div></div>`;
  }).join('');
}

function loadValidation(m){
  const h = (m.ligand_hash || '').toLowerCase();
  const expEl = document.getElementById('valExports');
  const detEl = document.getElementById('valDetail');
  renderValSteps('DOCKED');
  expEl.innerHTML = '';
  detEl.innerHTML = 'Vérification du rapport de validation holo-récepteur…';
  if(!h || h.length !== 64){ detEl.innerHTML = 'Statut actuel : <strong>DOCKED</strong> (pose Vina 1.2.7 uniquement, pas encore de rapport multi-seed).'; return; }
  fetch('/api/validations/' + h + '.json').then(r => r.ok ? r.json() : null).then(rep => {
    if(!rep){
      renderValSteps('DOCKED');
      detEl.innerHTML = 'Statut actuel : <span class="ch-badge ch-badge-cyan">DOCKED</span> — Recertification AutoDock Vina 1.2.7 disponible. Validation comparative complète (contrôle positif RMSD + Vinardo) non encore exécutée pour cette molécule.';
      return;
    }
    const st = (rep.candidate && rep.candidate.status === 'COMPUTATIONALLY_VALIDATED') ? 'COMPUTATIONALLY_VALIDATED' : 'DOCKED';
    renderValSteps(st);
    expEl.innerHTML = `<a class="ch-btn ch-btn-teal ch-btn-sm" href="/api/validations/${h}.pdf" target="_blank" rel="noopener">Rapport PDF ↗</a> <a class="ch-btn ch-btn-sm" href="/api/validations/${h}.json" target="_blank" rel="noopener">JSON Reproductible</a>`;
    const pc = rep.positive_control_redocking || {};
    const rows = (rep.benchmark || []).map(b => {
      const hl = b.name === (rep.candidate && rep.candidate.id) ? ' style="background:rgba(49,133,255,.10);font-weight:600"' : '';
      const hb = (b.interactions && b.interactions.hydrogen_bonds) ? b.interactions.hydrogen_bonds.length : 0;
      const cl = (b.interactions && b.interactions.steric_clashes_lt_2_2A) ? b.interactions.steric_clashes_lt_2_2A.length : 0;
      const rmsd = b.rmsd_vs_crystal_A != null ? `<span class="c-green">${b.rmsd_vs_crystal_A} Å (PASS)</span>` : '—';
      return `<tr${hl}><td>${b.name} <span class="muted">(${b.role})</span></td><td class="mono">${b.vina.mean_kcal.toFixed(3)} ± ${b.vina.std_kcal.toFixed(3)}</td><td class="mono">${b.vinardo.mean_kcal.toFixed(3)} ± ${b.vinardo.std_kcal.toFixed(3)}</td><td class="mono">${rmsd}</td><td class="mono">${hb}</td><td class="mono">${cl}</td></tr>`;
    }).join('');
    detEl.innerHTML = `
      <div style="display:flex;gap:10px;flex-wrap:wrap;margin-bottom:10px;align-items:center">
        <span class="ch-badge ch-badge-green">Contrôle positif ${pc.ligand||'CP6'} : RMSD ${pc.rmsd_angstrom} Å (&lt; 2,0 Å PASS)</span>
        <span class="ch-badge">Holo-récepteur : ${rep.protein_3qgt ? rep.protein_3qgt.cofactor_preserved : 'NDP'}</span>
        <span class="ch-badge ch-badge-amber">In-silico uniquement — non validé wet-lab</span>
      </div>
      <div class="ch-table-wrap"><table class="ch-table"><thead><tr><th>Molécule</th><th>Vina (kcal/mol)</th><th>Vinardo (kcal/mol)</th><th>RMSD Cristal</th><th>H-Bonds</th><th>Clashes</th></tr></thead><tbody>${rows}</tbody></table></div>`;
  }).catch(()=>{
    renderValSteps('DOCKED');
    detEl.innerHTML = 'Statut actuel : <strong>DOCKED</strong>.';
  });
}

function molEngine(m){
  if(m.engine_version) return m.engine_version;
  return 'MolHash-V3';
}
function molStatus(m){
  if(m.experimentally_confirmed) return 'EXPERIMENTALLY_CONFIRMED';
  if(m.lab_certified || m.insilico_validated) return 'CERTIFIED_IN_SILICO';
  if(m.positive_control_passed === false) return 'PC_FAIL';
  if(m.vina_kcal != null) return 'DOCK_PASS';
  return 'CHEM_VALID';
}
function molRejectReasons(m){
  const r = [];
  if(m.positive_control_passed === false) r.push('PC_FAIL (contrôle positif cible)');
  if(m.pains_clean === false) r.push('PAINS alert');
  if(m.brenk_clean === false) r.push('Brenk alert');
  if(m.lipinski === false) r.push('Lipinski');
  if(m.veber === false) r.push('Veber');
  if(m.sa_pass === false) r.push('SA Score élevé');
  if(m.beats_decoys === false) r.push('Ne bat pas les decoys appariés');
  if(m.clashes != null && m.clashes > 0) r.push(m.clashes + ' clash(es) stérique(s)');
  return r;
}
function downloadMolReport(idx){
  const m = allMols[idx]; if(!m) return;
  const rep = {
    schema: 'curahash-certification-report-v3',
    engine_version: molEngine(m),
    scientific_status: molStatus(m),
    disclaimer: 'Computational predictions are not proof of biological activity. Experimental validation is required.',
    candidate: m,
    rejection_reasons: molRejectReasons(m)
  };
  const blob = new Blob([JSON.stringify(rep, null, 2)], {type:'application/json'});
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = 'curahash_' + (m.ligand_hash||'candidate').slice(0,12) + '_report.json';
  a.click();
}
function exportFilteredCsv(){
  const rows = getFilteredMols();
  const hdr = ['candidate_id','scaffold','pdb_id','target_id','mw_da','vina_kcal','vinardo_kcal','enrichment_vina_kcal','pains_clean','brenk_clean','sa_score','status','engine_version','inchikey','smiles'];
  const esc = v => '"' + String(v ?? '').replace(/"/g,'""') + '"';
  const lines = [hdr.join(',')].concat(rows.map(([m])=>[
    m.ligand_hash||'', m.scaffold||'', m.pdb_id||m.pdb||'', m.target_id||'',
    m.mw_da??'', m.vina_kcal??'', m.vinardo_kcal??'', m.enrichment_vina_kcal??'',
    m.pains_clean??'', m.brenk_clean??'', m.sa_score??'', molStatus(m), molEngine(m),
    m.inchikey||'', m.smiles||''
  ].map(esc).join(',')));
  const blob = new Blob([lines.join('\n')], {type:'text/csv;charset=utf-8'});
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = 'curahash_science_v3_export.csv';
  a.click();
}

function selectMol(idx){
  const m = allMols[idx]; if(!m) return;
  const pdb = (m.pdb_id || m.pdb || '').toUpperCase();
  const sdfUrl = m.sdf_url || (m.sdf_file ? '/api/certified/' + encodeURIComponent(m.sdf_file) : '');
  const st = molStatus(m);
  const cid = (m.ligand_hash || '').slice(0, 12) || ('#' + idx);
  if(m.ligand_hash && history.replaceState){
    history.replaceState(null, '', '/science?id=' + encodeURIComponent(m.ligand_hash));
  }
  document.getElementById('v3dTitle').textContent = (pdb||m.target_id||'PDB') + ' · ' + (m.scaffold||m.family||'Ligand 3D') + ' · ' + molEngine(m);
  document.getElementById('v3dSub').textContent = (m.scaffold||m.family||'Candidat') + ' (' + (pdb||m.target_id||'') + ' · ' + cid + ')';
  const bdg = document.getElementById('v3dBadge');
  bdg.textContent = st;
  bdg.className = 'ch-badge ' + (st === 'CERTIFIED_IN_SILICO' ? 'ch-badge-green' : (st === 'PC_FAIL' ? 'ch-badge-red' : 'ch-badge-cyan'));

  const sdfBtn = sdfUrl ? `<a class="ch-btn ch-btn-teal ch-btn-sm" href="${sdfUrl}">.SDF 3D</a>` : '';
  const pdbBtn = pdb ? `<a class="ch-btn ch-btn-sm" href="/pdb/${encodeURIComponent(pdb)}.pdb">.PDB</a>` : '';
  const cInfo = (window.campMap && (window.campMap[m.target_id] || window.campMap[pdb])) || null;
  const cLabel = cInfo
    ? `<strong>${cInfo.target_id}</strong> · ${cInfo.name || pdb}${cInfo.disease ? ' <span class="muted">(' + cInfo.disease + ')</span>' : ''}`
    : `<strong>${m.target_id || '—'}</strong> · PDB ${pdb || '—'}`;
  const seedsTxt = Array.isArray(m.vina_seeds) && m.vina_seeds.length
    ? m.vina_seeds.map(x=>Number(x).toFixed(2)).join(' / ') + (m.vina_std!=null ? ' (σ=' + Number(m.vina_std).toFixed(2) + ')' : '')
    : '—';
  const rej = molRejectReasons(m);
  const rejHtml = rej.length
    ? `<div class="k">Motifs non-certif.</div><div class="v small" style="color:#fca5a5">${rej.join(' · ')}</div>`
    : `<div class="k">Contrôles stricts</div><div class="v small c-green">PC_PASS · DOCK_PASS · VINARDO_PASS · DECOY_PASS · GEOMETRY_PASS</div>`;
  document.getElementById('v3dKv').innerHTML = `
    <div class="k">Candidate ID &amp; Moteur</div><div class="v mono small">${m.ligand_hash||'—'} · <span class="ch-badge ch-badge-purple">${molEngine(m)}</span></div>
    <div class="k">Cible thérapeutique</div><div class="v small">${cLabel}</div>
    <div class="k">Vina 1.2.7 (3 seeds)</div><div class="v mono c-cyan"><strong>${m.vina_kcal!=null?Number(m.vina_kcal).toFixed(2)+' kcal/mol':'—'}</strong> <span class="muted small">[${seedsTxt}]</span></div>
    <div class="k">Vinardo &amp; Decoys</div><div class="v mono small">Vinardo: <strong>${m.vinardo_kcal!=null?Number(m.vinardo_kcal).toFixed(2):'—'}</strong> · Decoys moy: ${m.decoy_vina_mean!=null?Number(m.decoy_vina_mean).toFixed(2):'—'} · Δ: <strong class="c-green">${m.enrichment_vina_kcal!=null?Number(m.enrichment_vina_kcal).toFixed(2)+' kcal/mol':'—'}</strong></div>
    <div class="k">Interactions</div><div class="v mono small">H-Bonds: ${m.hbonds??'—'} · Clashes (&lt;2,2Å): ${m.clashes??'—'} · Contrôle positif: ${m.positive_control_passed?'PC_PASS':'—'}</div>
    <div class="k">Canonical SMILES</div><div class="v mono small" style="word-break:break-all">${m.smiles||'—'}</div>
    <div class="k">InChIKey</div><div class="v mono small">${m.inchikey||'—'}</div>
    <div class="k">Descripteurs RDKit</div><div class="v mono small">MW ${m.mw_da!=null?Number(m.mw_da).toFixed(1)+' Da':'—'} · LogP ${m.logp!=null?Number(m.logp).toFixed(2):'—'} · TPSA ${m.tpsa!=null?Number(m.tpsa).toFixed(1):'—'} · QED ${m.qed!=null?Number(m.qed).toFixed(3):'—'} · SA ${m.sa_score!=null?Number(m.sa_score).toFixed(2):'—'}</div>
    <div class="k">Filtres Médicinaux</div><div class="v small">PAINS=${m.pains_clean?'0 (OK)':'Alerte'} · Brenk=${m.brenk_clean?'0 (OK)':'Alerte'} · Lipinski=${m.lipinski?'OK':'Non'} · Veber=${m.veber?'OK':'Non'}</div>
    ${rejHtml}
    <div class="k">Exports &amp; Liens</div><div class="v" style="display:flex;gap:6px;flex-wrap:wrap">${sdfBtn} ${pdbBtn} <button class="ch-btn ch-btn-sm" type="button" onclick="downloadMolReport(${idx})">Rapport JSON</button> <button class="ch-btn ch-btn-sm" type="button" onclick="chCopy(location.href,this)">Lien fiche</button> <a class="ch-btn ch-btn-sm" href="https://www.rcsb.org/structure/${pdb}" target="_blank" rel="noopener">RCSB ↗</a> <a class="ch-btn ch-btn-sm" href="https://pubchem.ncbi.nlm.nih.gov/#query=${encodeURIComponent(m.inchikey||m.smiles||'')}" target="_blank" rel="noopener">PubChem ↗</a></div>`;

  const bib = `@misc{curahash_${(pdb||'pdb').toLowerCase()}_${cid}, title={CuraHash In-Silico Candidate ${m.scaffold||''} (${cid}) for PDB ${pdb}}, howpublished={https://curahash.be/science?id=${m.ligand_hash||''}}, note={${molEngine(m)}, AutoDock Vina 1.2.7 ${m.vina_kcal} kcal/mol, Vinardo ${m.vinardo_kcal??'N/A'}, InChIKey ${m.inchikey||'N/A'}}}`;
  document.getElementById('v3dBib').innerHTML = bib + `<button class="ch-btn ch-btn-sm ch-copy-btn" onclick="chCopy(this.parentNode.childNodes[0].textContent,this)">Copier</button>`;

  loadValidation(m);
  if(sdfUrl){
    const pdbProm = !pdb ? Promise.resolve('') : (pdbCache[pdb] !== undefined ? Promise.resolve(pdbCache[pdb]) : fetch('/pdb/' + encodeURIComponent(pdb) + '.pdb').then(r=>r.ok?r.text():'').then(t=>pdbCache[pdb]=t).catch(()=>''));
    Promise.all([fetch(sdfUrl).then(r=>r.text()), pdbProm]).then(([sdf, pdbTxt])=>{
      curSdfTxt = sdf; curPdbTxt = pdbTxt;
      if(typeof $3Dmol === 'undefined') setTimeout(renderSci3D, 350); else renderSci3D();
    }).catch(()=>{});
  }
}

function getFilteredMols(){
  const q = (document.getElementById('scSearch')?.value||'').trim().toLowerCase();
  const pdbF = (document.getElementById('scPdbFilter')?.value||'').toUpperCase();
  const engF = document.getElementById('scEngineFilter')?.value||'';
  const sortBy = document.getElementById('scSort')?.value||'vina';
  const rows = allMols.map((m,i)=>[m,i]).filter(([m])=>{
    const st = molStatus(m);
    if(scFilter==='cert' && st !== 'CERTIFIED_IN_SILICO') return false;
    if(scFilter==='other' && st === 'CERTIFIED_IN_SILICO') return false;
    const mpdb = (m.pdb_id||m.pdb||'').toUpperCase();
    if(pdbF && mpdb !== pdbF) return false;
    if(engF && molEngine(m) !== engF) return false;
    if(q){
      const cInfo = (window.campMap && (window.campMap[m.target_id] || window.campMap[mpdb])) || {};
      const hay = `${m.ligand_hash||''} ${mpdb} ${m.target_id||''} ${cInfo.name||''} ${cInfo.disease||''} ${m.scaffold||''} ${m.smiles||''} ${m.inchikey||''} ${st}`.toLowerCase();
      if(!hay.includes(q)) return false;
    }
    return true;
  });
  rows.sort(([a],[b])=>{
    if(sortBy==='vinardo') return (a.vinardo_kcal??99) - (b.vinardo_kcal??99);
    if(sortBy==='date') return (b.certified_at??0) - (a.certified_at??0);
    if(sortBy==='status') return (b.lab_certified?1:0) - (a.lab_certified?1:0) || (a.vina_kcal??99) - (b.vina_kcal??99);
    return (a.vina_kcal??99) - (b.vina_kcal??99);
  });
  return rows;
}

function renderMols(){
  const rows = getFilteredMols();
  const cntEl = document.getElementById('scCountShown');
  if(cntEl) cntEl.textContent = rows.length + ' / ' + allMols.length;
  document.getElementById('scBody').innerHTML = rows.slice(0, 250).map(([m,i])=>{
    const st = molStatus(m);
    const stB = st==='CERTIFIED_IN_SILICO' ? '<span class="ch-badge ch-badge-green">CERTIFIED_IN_SILICO</span>' : `<span class="ch-badge">${st}</span>`;
    const painsB = m.pains_clean===true ? '<span class="c-green mono">0</span>' : (m.pains_clean===false ? '<span style="color:#f87171" class="mono">Alert</span>' : '—');
    const brenkB = m.brenk_clean===true ? '<span class="c-green mono">0</span>' : (m.brenk_clean===false ? '<span style="color:#fbbf24" class="mono">Alert</span>' : '—');
    const sdfUrl = m.sdf_url || (m.sdf_file ? '/api/certified/' + encodeURIComponent(m.sdf_file) : '');
    const dec = m.enrichment_vina_kcal!=null ? (Number(m.enrichment_vina_kcal)>0?'+':'') + Number(m.enrichment_vina_kcal).toFixed(2) : '—';
    const decCls = m.beats_decoys ? 'c-green' : 'muted';
    return `<tr class="clickable" onclick="selectMol(${i})">
      <td class="mono small">${(m.ligand_hash||'—').slice(0,10)}</td>
      <td>
        <div><strong>${m.scaffold||m.family||'—'}</strong></div>
        <div class="mono small muted" title="Cliquer pour copier SMILES" onclick="event.stopPropagation();chCopy('${(m.smiles||'').replace(/'/g,'')}',null)">${chShort(m.smiles,22,8)}</div>
      </td>
      <td class="mono"><strong>${m.pdb_id||m.pdb||m.target_id||'—'}</strong></td>
      <td class="mono">${m.mw_da!=null?Number(m.mw_da).toFixed(0):'—'}</td>
      <td class="mono c-cyan"><strong>${m.vina_kcal!=null?Number(m.vina_kcal).toFixed(2):'—'}</strong></td>
      <td class="mono">${m.vinardo_kcal!=null?Number(m.vinardo_kcal).toFixed(2):'—'}</td>
      <td class="mono ${decCls}">${dec}</td>
      <td>${painsB}</td>
      <td>${brenkB}</td>
      <td class="mono">${m.sa_score!=null?Number(m.sa_score).toFixed(2):'—'}</td>
      <td>${stB}</td>
      <td><span class="ch-badge ch-badge-purple mono">${molEngine(m)}</span></td>
      <td style="white-space:nowrap">
        <button class="ch-btn ch-btn-sm" onclick="event.stopPropagation();selectMol(${i});document.getElementById('sci3d').scrollIntoView({behavior:'smooth',block:'center'})">3D</button>
        ${sdfUrl?`<a class="ch-btn ch-btn-teal ch-btn-sm" href="${sdfUrl}" onclick="event.stopPropagation()">SDF</a>`:''}
        <button class="ch-btn ch-btn-sm" onclick="event.stopPropagation();downloadMolReport(${i})">JSON</button>
      </td>
    </tr>`;
  }).join('') || '<tr><td colspan="13" class="muted">Aucun candidat correspondant aux filtres.</td></tr>';
}

async function loadScience(){
  const [cert, camps, info] = await Promise.all([
    fetch('/api/certified').then(r=>r.json()).catch(()=>({molecules:[]})),
    fetch('/api/campaigns').then(r=>r.json()).catch(()=>({campaigns:[]})),
    fetch('/api/info').then(r=>r.json()).catch(()=>({})),
  ]);
  allMols = cert.molecules || [];
  window.campMap = {};
  (camps.campaigns || []).forEach(c => {
    if (c.target_id) window.campMap[c.target_id] = c;
    const cp = String(c.pdb || '').replace(/^PDB:/i, '').split(/\s+/)[0].toUpperCase();
    if (cp) window.campMap[cp] = c;
  });
  const pdbSel = document.getElementById('scPdbFilter');
  if(pdbSel){
    const pdbs = [...new Set(allMols.map(m=>(m.pdb_id||m.pdb||'').toUpperCase()).filter(Boolean))].sort();
    pdbSel.innerHTML = '<option value="">Toutes PDB ('+pdbs.length+')</option>' + pdbs.map(p=>`<option value="${p}">${p}</option>`).join('');
  }
  document.getElementById('scTargets').textContent = (camps.campaigns||[]).length || 10;
  document.getElementById('scCert').textContent = Number(cert.lab_certified ?? allMols.filter(m=>m.lab_certified).length);
  document.getElementById('scTot').textContent = Number(cert.count ?? allMols.length);
  document.getElementById('scBlocks').textContent = Number(info.discoveries_count ?? info.height ?? 0).toLocaleString();
  const best = allMols.reduce((b,m)=> (m.vina_kcal!=null && m.vina_kcal < b) ? m.vina_kcal : b, 0);
  document.getElementById('scBest').textContent = best < 0 ? best.toFixed(2)+' kcal/mol' : '—';
  renderMols();

  const wantId = new URLSearchParams(location.search).get('id');
  const deepIdx = wantId ? allMols.findIndex(m=>(m.ligand_hash||'').toLowerCase()===wantId.toLowerCase()) : -1;
  const firstIdx = deepIdx >= 0 ? deepIdx : allMols.findIndex(m=>m.lab_certified && (m.sdf_url||m.sdf_file));
  if(firstIdx >= 0) selectMol(firstIdx);
  else if(allMols.length > 0) selectMol(0);

  document.getElementById('scCamps').innerHTML = (camps.campaigns||[]).map(c=>`
    <div class="ch-card">
      <div class="ch-card-head">
        <strong>${c.name||c.target_id}</strong>
        <a class="ch-badge ch-badge-purple mono" href="https://www.rcsb.org/structure/${(c.pdb||'').replace(/^PDB:/i,'').split(/\s+/)[0]}" target="_blank" rel="noopener">PDB ${(c.pdb||'—').replace(/^PDB:/i,'').split(/\s+/)[0]}</a>
      </div>
      <div class="small muted" style="margin-bottom:10px">${c.disease||''}</div>
      <div class="ch-kv-grid">
        <div class="k">Meilleure affinité</div><div class="v mono c-cyan">${c.best_affinity_kcal!=null?Number(c.best_affinity_kcal).toFixed(2)+' kcal/mol':'N/A'}</div>
        <div class="k">Candidats</div><div class="v mono">${Number(c.candidates_found||0).toLocaleString()}</div>
      </div>
    </div>`).join('');
}
loadScience();
</script>
</body>
</html>"###;

const WALLET_HTML: &str = r###"<!doctype html>
<html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Web Wallet Non-Custodial — CuraHash (CURA)</title>
<link rel="stylesheet" href="/theme.css">
<style>
/* Wallet Pro Theme aligned 100% with /theme.css (#080D18 / #0D1524 / #111C2D / #243249 / #22D3EE) */
body { background: var(--bg) !important; color: var(--text) !important; }
.wrap { max-width: 1200px; margin: 0 auto; padding: 24px 24px 64px; }
h1 { margin: 0 0 8px; font-size: 26px; font-weight: 800; letter-spacing: -.025em; color: var(--text); }
.grad-txt { color: var(--cyan); background: none; -webkit-text-fill-color: var(--cyan); }
.lead { margin: 0 0 20px; font-size: 14px; color: var(--muted); }
.status-pill {
  display: inline-flex; align-items: center; gap: 7px; font-size: 11.5px; font-weight: 600;
  color: var(--teal); background: rgba(20,184,166,.12); border: 1px solid rgba(20,184,166,.3);
  padding: 4px 10px; border-radius: 6px; margin-bottom: 12px;
}
.status-pill .pulse { width: 7px; height: 7px; border-radius: 50%; background: var(--green); }
.kpis { display: grid; grid-template-columns: repeat(auto-fit, minmax(210px, 1fr)); gap: 12px; margin: 18px 0; }
.kpi {
  background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius);
  padding: 15px 18px; transition: border-color .15s;
}
.kpi:hover { border-color: var(--border-hi); }
.kpi .lbl { font-size: 11px; text-transform: uppercase; letter-spacing: .04em; color: var(--muted); font-weight: 600; margin-bottom: 4px; }
.kpi .val { font-size: 22px; font-weight: 800; letter-spacing: -.02em; color: var(--text); font-variant-numeric: tabular-nums; }
.kpi .sub { font-size: 12px; color: var(--muted); margin-top: 3px; }
.grid2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; margin: 16px 0; }
.grid3 { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 16px; margin: 16px 0; }
@media (max-width: 860px) { .grid2, .grid3 { grid-template-columns: 1fr; } }
.card {
  background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius);
  padding: 20px 22px; margin-bottom: 16px; box-shadow: none;
}
.card h2 { margin: 0 0 10px; font-size: 16px; font-weight: 700; letter-spacing: -.01em; display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
.card h3 { margin: 0 0 8px; font-size: 14.5px; font-weight: 700; }
.err-banner { display: none; background: rgba(239,68,68,.12); border: 1px solid rgba(239,68,68,.35); color: #FCA5A5; padding: 10px 14px; border-radius: 8px; margin: 12px 0; font-size: 13px; font-weight: 600; }
.tbl-wrap { overflow-x: auto; margin-top: 10px; }
table { width: 100%; border-collapse: collapse; font-size: 13px; font-variant-numeric: tabular-nums; }
th { text-align: left; color: var(--muted); font-weight: 600; font-size: 11px; text-transform: uppercase; letter-spacing: .04em; padding: 10px 12px; border-bottom: 1px solid var(--border); background: var(--bg-2); }
td { padding: 10px 12px; border-bottom: 1px solid rgba(36,50,73,.6); vertical-align: middle; }
tr:hover td { background: rgba(22,35,56,.65); }
tr:last-child td { border-bottom: none; }
.pill { display: inline-flex; align-items: center; gap: 5px; padding: 2px 8px; border-radius: 6px; font-size: 11px; font-weight: 600; border: 1px solid transparent; }
.pill-g { background: rgba(34,197,94,.12); color: var(--green); border-color: rgba(34,197,94,.3); }
.pill-r { background: rgba(239,68,68,.12); color: var(--red); border-color: rgba(239,68,68,.3); }
.pill-b { background: rgba(34,211,238,.1); color: var(--cyan); border-color: rgba(34,211,238,.28); }
.pill-a { background: rgba(245,158,11,.12); color: var(--amber); border-color: rgba(245,158,11,.3); }
.input-row, .row { display: flex; gap: 10px; flex-wrap: wrap; margin-top: 10px; align-items: center; }
input, textarea, select {
  width: 100%; background: var(--bg-2) !important; border: 1px solid var(--border) !important;
  color: var(--text) !important; padding: 9px 12px; border-radius: var(--radius-sm);
  font-size: 13.5px; font-family: inherit; transition: border-color .15s;
}
input::placeholder, textarea::placeholder { color: var(--muted-2); }
input:focus, textarea:focus, select:focus { outline: none; border-color: var(--cyan) !important; box-shadow: none; }
input[type=file] { padding: 7px; cursor: pointer; }
.wrap button, .wrap .btn {
  display: inline-flex; align-items: center; justify-content: center; gap: 7px;
  padding: 8px 15px; border-radius: var(--radius-sm); font-weight: 700; font-size: 13px;
  cursor: pointer; border: 1px solid var(--cyan); background: var(--cyan); color: #04101D;
  transition: background .15s, border-color .15s; text-decoration: none;
}
.wrap button:hover, .wrap .btn:hover { background: #67E8F9; border-color: #67E8F9; color: #04101D; filter: none; transform: none; text-decoration: none; }
.wrap button.sec, .wrap .btn-sec { background: var(--surface-2) !important; color: var(--text) !important; border: 1px solid var(--border) !important; font-weight: 600; }
.wrap button.sec:hover, .wrap .btn-sec:hover { border-color: var(--border-hi) !important; background: #1C2E4A !important; }
.wrap button.danger { background: rgba(239,68,68,.14) !important; color: #FCA5A5 !important; border: 1px solid rgba(239,68,68,.38) !important; font-weight: 600; }
.wrap button.danger:hover { background: rgba(239,68,68,.24) !important; }
.btn-sm { padding: 5px 10px; font-size: 12px; }
.tabs { display: inline-flex; background: var(--bg-2); border: 1px solid var(--border); border-radius: var(--radius-sm); padding: 3px; gap: 2px; margin: 10px 0; flex-wrap: wrap; }
.tab { background: transparent; border: 0; color: var(--muted); padding: 6px 12px; border-radius: 6px; cursor: pointer; font-weight: 600; font-size: 12.5px; }
.tab:hover { color: var(--text); background: transparent; }
.tab.active { background: var(--surface-2); color: var(--cyan); }
.box, .cmd-box {
  background: var(--bg-2); border: 1px solid var(--border); border-radius: var(--radius-sm);
  padding: 11px 13px; font-family: 'JetBrains Mono', monospace; font-size: 12.5px;
  color: #CBD5E1; word-break: break-all; margin-top: 6px;
}
.warn {
  background: rgba(245,158,11,.08); border: 1px solid rgba(245,158,11,.32); color: #FDE68A;
  padding: 12px 15px; border-radius: var(--radius-sm); margin: 14px 0; font-size: 13px;
}
label { display: block; font-size: 12px; font-weight: 600; color: var(--muted); margin-top: 10px; margin-bottom: 4px; text-transform: uppercase; letter-spacing: .03em; }
.msg { margin-top: 10px; font-size: 13px; }
.vault-item {
  display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap;
  padding: 11px 14px; background: var(--bg-2); border: 1px solid var(--border);
  border-radius: var(--radius-sm); margin-top: 8px;
}
.vault-item.active { border-color: var(--teal); background: rgba(20,184,166,.1); }
details { margin-top: 12px; background: var(--bg-2); border: 1px solid var(--border); border-radius: var(--radius-sm); padding: 10px 14px; }
summary { cursor: pointer; font-weight: 600; font-size: 13px; color: var(--cyan); }
footer { margin-top: 40px; padding-top: 18px; border-top: 1px solid var(--border); color: var(--muted); font-size: 12px; display: flex; justify-content: space-between; flex-wrap: wrap; gap: 10px; }
</style></head><body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-brand-tag">Testnet</span>
    </a>
    <div class="ch-links" id="chNavLinks"><a href="/" class="">Accueil</a><a href="/pool" class="">Minage</a><a href="/blocks" class="">Blocs</a><a href="/explorer" class="">Explorateur</a><a href="/science" class="">Science</a><a href="/research-observatory" class="">Observatory</a><a href="/wallet" class="active">Wallet</a><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Docs</a><a href="#contact" onclick="openChContact(event)">Contact</a></div>
    <div class="ch-nav-right">
      <div class="ch-net-pill" id="chNetPill"><span class="ch-dot"></span><span class="mono" id="chNavHeight">Testnet Live</span></div>
      <div class="ch-lang">
        <button class="ch-lang-btn active" data-lang="fr" onclick="window.__chSetLang&&window.__chSetLang('fr')">FR</button>
        <button class="ch-lang-btn" data-lang="en" onclick="window.__chSetLang&&window.__chSetLang('en')">EN</button>
      </div>
      <a class="ch-btn ch-btn-primary ch-nav-cta" href="/pool">Start Mining</a>
      <button class="ch-nav-burger" aria-label="Menu" onclick="document.getElementById('chNavLinks').classList.toggle('open')">&#9776;</button>
    </div>
  </nav>
</header>
<div id="ch-node-update-banner" style="background:linear-gradient(90deg,rgba(245,158,11,.18),rgba(239,68,68,.16),rgba(245,158,11,.18));border-bottom:1px solid rgba(245,158,11,.45);color:#fef3c7;padding:10px 16px;font-size:13px;line-height:1.45;text-align:center;">
  <div style="max-width:1200px;margin:0 auto;display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:8px 14px;">
    <span style="background:#f59e0b;color:#0b1120;font-weight:800;padding:2px 8px;border-radius:999px;font-size:11px;letter-spacing:.04em;">NODE OPERATORS / OPÉRATEURS DE NŒUDS</span>
    <span><strong>Rotation des maladies active (#2120+ · Cancer → Alzheimer → Parkinson → AMR) :</strong> mettez à jour votre nœud (<code style="background:rgba(15,23,42,.7);padding:2px 6px;border-radius:4px;color:#fde68a;">git pull &amp;&amp; cargo build --release --bin cura-node</code>) · <em>Node operators: please rebuild cura-node to stay synced.</em> <span style="color:#86efac;font-weight:600;">Miners v1.1.0: NO update needed / Mineurs : aucune MAJ requise.</span></span>
  </div>
</div>
<div class="wrap">
  <div class="warn"><strong>100 % Non-Custodial (côté navigateur) :</strong> ta clé privée Ed25519 est générée et signée localement via WebCrypto + BLAKE3 + Bech32m. <strong>Aucune clé privée ne quitte jamais ton navigateur.</strong> Sauvegarde ton fichier keystore chiffré avant de fermer l'onglet.</div>

  <div class="card" id="vaultCard">
    <h2>Mes Wallets enregistrés <span class="pill pill-b" id="vaultCount">0</span></h2>
    <p class="muted small" style="margin-top:0">Créer un nouveau wallet <strong>ajoute</strong> un wallet à cette liste sans jamais effacer les précédents. Télécharge le fichier <code>.json</code> de chaque wallet pour ta sauvegarde.</p>
    <div class="input-row" style="margin-bottom:10px">
      <input type="password" id="vaultPw" placeholder="Mot de passe du coffre (optionnel : saisis-le ici puis clique sur Ouvrir ou Créer)">
    </div>
    <div id="vaultList"><div class="muted small">Aucun wallet enregistré pour l'instant.</div></div>
  </div>

  <div class="card">
    <h2>1. Ajouter ou Importer un Wallet CuraHash</h2>
    <div class="row">
      <button onclick="createWallet()">Créer un nouveau wallet (cura1...)</button>
      <button class="sec" onclick="document.getElementById('ksFile').click()">Importer un Keystore (.json)</button>
      <input type="file" id="ksFile" accept=".json" style="display:none" onchange="importKeystore(event)">
    </div>
    <div id="walletBox" style="display:none;margin-top:16px">
      <label>Ton Adresse CuraHash (Bech32m — copie-la dans <code>cura-miner --address ...</code>)</label>
      <div class="box" id="wAddr"></div>
      <div class="row">
        <button class="sec" onclick="navigator.clipboard.writeText(W.address)">Copier l'adresse</button>
        <button class="sec" onclick="refreshBal()">Actualiser le solde</button>
        <button class="sec" onclick="exportKeystore()">Exporter Keystore chiffré (AES-256-GCM)</button>
      </div>
      <div class="grid2" style="margin-top:14px">
        <div class="box">Solde: <strong id="wBal" style="color:#6ee7b7">0.00000000 CURA</strong><br>Nonce: <span id="wNonce">0</span> · Chain ID: <span id="wChain">2</span></div>
        <div class="box">Part actuelle du Testnet :<br><strong id="wPct" style="color:#fcd34d">0.00 %</strong><br><span style="font-size:11px;color:#94a3b8">1 % du Mainnet redistribué au prorata · Fin du Testnet : 20 000 blocs ou 27 janv. 2027</span></div>
      </div>
    </div>
    <div class="msg" id="wMsg"></div>
  </div>

  <div class="card" id="sendCard" style="display:none">
    <h2>2. Envoyer des CURA (Signature locale CURAHASH_TX_V2)</h2>
    <label>Adresse destinataire (<code>cura1...</code>)</label>
    <input id="toAddr" placeholder="cura1...">
    <div class="grid2">
      <div><label>Montant (CURA)</label><input id="sendAmt" type="number" step="0.0001" value="1.0"></div>
      <div><label>Frais réseau (min 0.0001 CURA)</label><input id="sendFee" type="number" step="0.0001" value="0.0001"></div>
    </div>
    <div class="row"><button onclick="sendTransfer()">Signer localement &amp; Diffuser</button></div>
    <div class="msg" id="sendMsg"></div>
  </div>

  <div class="card" id="histCard" style="display:none">
    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;margin-bottom:10px">
      <h2 style="margin:0">Historique des transactions (Reçus, Envoyés &amp; Minage 1 à 1)</h2>
      <div style="display:flex;gap:6px;flex-wrap:wrap">
        <button class="secondary" onclick="setTxFilter('all')" id="tf_all" style="padding:6px 10px;font-size:12px">Toutes</button>
        <button class="secondary" onclick="setTxFilter('in')" id="tf_in" style="padding:6px 10px;font-size:12px">Reçus</button>
        <button class="secondary" onclick="setTxFilter('out')" id="tf_out" style="padding:6px 10px;font-size:12px">Envoyés</button>
        <button class="secondary" onclick="setTxFilter('mine')" id="tf_mine" style="padding:6px 10px;font-size:12px">Minage</button>
        <button class="secondary" onclick="refreshTxHistory()" style="padding:6px 10px;font-size:12px">Actualiser</button>
      </div>
    </div>
    <div class="grid2" style="margin-bottom:12px">
      <div class="box" style="font-size:12px">Total reçu (transferts + minage) : <strong id="hTotIn" style="color:#34d399">0.0000 CURA</strong><br>Paiements minage affichés : <span id="hCntMine">0</span></div>
      <div class="box" style="font-size:12px">Total envoyé : <strong id="hTotOut" style="color:#f87171">0.0000 CURA</strong><br>Transactions affichées : <span id="hCntAll">0</span></div>
    </div>
    <div style="overflow-x:auto;max-height:440px;overflow-y:auto;border:1px solid rgba(148,163,184,.18);border-radius:10px">
      <table style="width:100%;border-collapse:collapse;font-size:12px">
        <thead>
          <tr style="background:rgba(15,23,42,.75);text-align:left;color:#94a3b8;position:sticky;top:0">
            <th style="padding:8px 10px">Date</th>
            <th style="padding:8px 10px">Sens / Type</th>
            <th style="padding:8px 10px">Contrepartie</th>
            <th style="padding:8px 10px">Bloc / Statut</th>
            <th style="padding:8px 10px;text-align:right">Montant</th>
            <th style="padding:8px 10px;text-align:right">Frais</th>
            <th style="padding:8px 10px">TxID</th>
          </tr>
        </thead>
        <tbody id="txHistBody">
          <tr><td colspan="7" style="padding:14px;text-align:center;color:#94a3b8">Chargement de l'historique...</td></tr>
        </tbody>
      </table>
    </div>
  </div>

  <div class="card" id="labCard" style="display:none;border-color:rgba(34,211,238,.45)">
    <h2>4. Portail Campagne Labo Payante (Soumettre sa propre cible PDB en CURA)</h2>
    <p style="font-size:13px;color:var(--muted);margin-top:0">Un laboratoire soumet sa propre protéine cible (ID PDB ou hash SHA256 confidentiel + clé d'embargo optionnelle) en déposant au moins <strong>100 CURA</strong> : <strong>50 % brûlés</strong> (déflation) + <strong>50 % reversés en bonus</strong> aux mineurs qui trouvent les meilleurs candidats.</p>
    <div class="grid2">
      <div><label>Identifiant Campagne (ex: LAB-2026-01)</label><input id="labTid" value="LAB-2026-01"></div>
      <div><label>Nom de la cible protéique</label><input id="labName" placeholder="Ex: SARS-CoV-2 Mpro / Acinetobacter PBP"></div>
      <div><label>Maladie / Pathogène</label><input id="labDis" placeholder="Ex: Antibiotique multi-résistant"></div>
      <div><label>Référence RCSB PDB (ou ID interne)</label><input id="labPdb" placeholder="Ex: 6LU7"></div>
      <div><label>Dépôt Campagne (min 100 CURA)</label><input id="labDep" type="number" min="100" step="10" value="100"></div>
      <div><label>Clé publique / Hash PDB confidentiel (optionnel)</label><input id="labEmbargo" placeholder="Hash SHA256 PDB ou clé d'embargo labo"></div>
    </div>
    <div style="margin:10px 0;padding:10px 12px;border:1px dashed rgba(34,211,238,.45);border-radius:10px;background:rgba(15,23,42,.35)">
      <label style="display:block;font-size:12px;margin-bottom:6px"><strong>Validation directe d'un fichier structure <code>.pdb</code> (optionnel, max 2 Mo) :</strong></label>
      <input type="file" id="labPdbFile" accept=".pdb,.ent,.txt" onchange="validateUploadedPdb(this)">
      <div id="labPdbInfo" style="font-size:12px;color:var(--muted);margin-top:6px"></div>
    </div>
    <div class="row"><button onclick="sendLabCampaign()">Signer &amp; Publier la Campagne Labo (CURA)</button></div>
    <div class="msg" id="labMsg"></div>
  </div>

  <div class="card" id="voteCard" style="display:none">
    <h2>3. Voter pour une Campagne Scientifique (50 % brûlé + 50 % bonus mineurs)</h2>
    <div class="grid2">
      <div><label>Cible Protéique PDB</label>
        <select id="voteTarget">
          <option value="TARGET-001">TARGET-001 — MRSA PBP2a (1VQQ)</option>
          <option value="TARGET-002">TARGET-002 — MDR-TB InhA (4TZK)</option>
          <option value="TARGET-003">TARGET-003 — Malaria PfDHFR (3QGT)</option>
          <option value="TARGET-004">TARGET-004 — A. baumannii PBP3 (3UE3)</option>
          <option value="TARGET-005">TARGET-005 — P. aeruginosa LpxC (3UHM)</option>
          <option value="TARGET-006">TARGET-006 — K. pneumoniae KPC-2 (5E1L)</option>
          <option value="TARGET-007">TARGET-007 — E. coli DNA Gyrase B (4K4O)</option>
          <option value="TARGET-008">TARGET-008 — SARS-CoV-2 Mpro (6LU7)</option>
          <option value="TARGET-009">TARGET-009 — Dengue NS2B-NS3 (2FOM)</option>
          <option value="TARGET-010">TARGET-010 — T. cruzi Cruzain (3IUT)</option>
        </select>
      </div>
      <div><label>Poids du vote (CURA)</label><input id="voteAmt" type="number" step="0.1" value="1.0"></div>
    </div>
    <div class="row"><button onclick="sendVote()">Signer &amp; Voter on-chain</button></div>
    <div class="msg" id="voteMsg"></div>
  </div>
</div>

<script>
// === Minimal pure-JS BLAKE3 (single-chunk <= 1024B, matches Rust blake3::hash bit-exact) ===
const IV=new Uint32Array([0x6A09E667,0xBB67AE85,0x3C6EF372,0xA54FF53A,0x510E527F,0x9B05688C,0x1F83D9AB,0x5BE0CD19]);
const MSG_PERM=[2,6,3,10,7,0,4,13,1,11,12,5,9,14,15,8];
function rotr(x,n){return(x>>>n)|(x<<(32-n));}
function g(st,a,b,c,d,mx,my){
  st[a]=(st[a]+st[b]+mx)>>>0; st[d]=rotr(st[d]^st[a],16);
  st[c]=(st[c]+st[d])>>>0;    st[b]=rotr(st[b]^st[c],12);
  st[a]=(st[a]+st[b]+my)>>>0; st[d]=rotr(st[d]^st[a],8);
  st[c]=(st[c]+st[d])>>>0;    st[b]=rotr(st[b]^st[c],7);
}
function compress(cv,blk,blen,flags){
  const m=new Uint32Array(16);
  for(let i=0;i<16;i++)m[i]=(blk[i*4]|(blk[i*4+1]<<8)|(blk[i*4+2]<<16)|(blk[i*4+3]<<24))>>>0;
  const st=new Uint32Array([cv[0],cv[1],cv[2],cv[3],cv[4],cv[5],cv[6],cv[7],IV[0],IV[1],IV[2],IV[3],0,0,blen>>>0,flags>>>0]);
  let cur=m;
  for(let r=0;r<7;r++){
    g(st,0,4,8,12,cur[0],cur[1]); g(st,1,5,9,13,cur[2],cur[3]); g(st,2,6,10,14,cur[4],cur[5]); g(st,3,7,11,15,cur[6],cur[7]);
    g(st,0,5,10,15,cur[8],cur[9]); g(st,1,6,11,12,cur[10],cur[11]); g(st,2,7,8,13,cur[12],cur[13]); g(st,3,4,9,14,cur[14],cur[15]);
    if(r<6){const nxt=new Uint32Array(16);for(let i=0;i<16;i++)nxt[i]=cur[MSG_PERM[i]];cur=nxt;}
  }
  const out=new Uint32Array(8);
  for(let i=0;i<8;i++)out[i]=(st[i]^st[i+8])>>>0;
  return out;
}
function blake3(bytes){
  let cv=new Uint32Array(IV), off=0, n=bytes.length, blkIdx=0;
  if(n===0){const b=new Uint8Array(64);cv=compress(cv,b,0,1|2|8);}
  else{
    while(off<n){
      const take=Math.min(64,n-off), b=new Uint8Array(64);
      b.set(bytes.subarray(off,off+take),0);
      let fl=0;
      if(blkIdx===0)fl|=1; // CHUNK_START
      if(off+take>=n)fl|=2|8; // CHUNK_END | ROOT
      cv=compress(cv,b,take,fl);
      off+=take; blkIdx++;
    }
  }
  const res=new Uint8Array(32);
  for(let i=0;i<8;i++){res[i*4]=cv[i]&255;res[i*4+1]=(cv[i]>>>8)&255;res[i*4+2]=(cv[i]>>>16)&255;res[i*4+3]=(cv[i]>>>24)&255;}
  return res;
}

// === Pure-JS Bech32m (hrp='cura', 20-byte BLAKE3(pubkey) payload, matches cura_core::pubkey_to_address) ===
const B32_CHAR='qpzry9x8gf2tvdw0s3jn54khce6mua7l';
function b32Polymod(vals){
  const GEN=[0x3b6a57b2,0x26508e6d,0x1ea119fa,0x3d4233dd,0x2a1462b3];
  let chk=1;
  for(const v of vals){const top=chk>>>25;chk=((chk&0x1ffffff)<<5)^v;for(let i=0;i<5;i++)if((top>>>i)&1)chk^=GEN[i];}
  return chk;
}
function b32EncodeBech32m(hrp,dataBytes){
  const words=[];let acc=0,bits=0;
  for(const b of dataBytes){acc=(acc<<8)|b;bits+=8;while(bits>=5){bits-=5;words.push((acc>>>bits)&31);}}
  if(bits>0)words.push((acc<<(5-bits))&31);
  const exp=[];for(let i=0;i<hrp.length;i++)exp.push(hrp.charCodeAt(i)>>>5);
  exp.push(0);for(let i=0;i<hrp.length;i++)exp.push(hrp.charCodeAt(i)&31);
  const pm=b32Polymod(exp.concat(words,[0,0,0,0,0,0]))^0x2bc830a3;
  const chk=[];for(let i=0;i<6;i++)chk.push((pm>>>(5*(5-i)))&31);
  return hrp+'1'+words.concat(chk).map(x=>B32_CHAR[x]).join('');
}
function toHex(u8){return Array.from(u8,b=>b.toString(16).padStart(2,'0')).join('');}
function u32le(v){const b=new Uint8Array(4);new DataView(b.buffer).setUint32(0,v,true);return b;}
function u64le(v){const b=new Uint8Array(8);new DataView(b.buffer).setBigUint64(0,BigInt(v),true);return b;}
function concatBytes(arrs){let n=0;for(const a of arrs)n+=a.length;const o=new Uint8Array(n);let p=0;for(const a of arrs){o.set(a,p);p+=a.length;}return o;}

let W=null; // { keyPair, pubHex, address, nonce, chainId }


const LS_KS_KEY = "curahash_saved_keystore_v1";
const LS_VAULT_KEY = "curahash_wallets_vault_v2";
const SS_PK_KEY = "curahash_session_pkcs8_v1";
const SS_PUB_KEY = "curahash_session_pub_v1";

function fromHex(h){const o=new Uint8Array(h.length/2);for(let i=0;i<o.length;i++)o[i]=parseInt(h.slice(i*2,i*2+2),16);return o;}

function getVault(){
  let list=[];
  try{ list=JSON.parse(localStorage.getItem(LS_VAULT_KEY)||"[]"); }catch(e){ list=[]; }
  // One-time migration from legacy single keystore, then clear legacy key so delete works permanently!
  try{
    const legacy=localStorage.getItem(LS_KS_KEY);
    if(legacy){
      const ks=JSON.parse(legacy);
      if(ks && ks.address && !list.some(x=>x.address===ks.address)){
        list.push({address:ks.address, pubkey_hex:ks.pubkey_hex, label:"Wallet principal", keystore:ks, created_at:Date.now()});
        localStorage.setItem(LS_VAULT_KEY, JSON.stringify(list));
      }
      localStorage.removeItem(LS_KS_KEY);
    }
  }catch(e){}
  return list;
}

function saveVault(list){
  localStorage.setItem(LS_VAULT_KEY, JSON.stringify(list));
  renderVault();
}

function upsertVaultEntry(entry){
  const list=getVault();
  const idx=list.findIndex(x=>x.address===entry.address);
  if(idx>=0){
    list[idx]={...list[idx], ...entry};
  }else{
    list.push(entry);
  }
  saveVault(list);
}

function downloadJsonObj(obj, addr){
  const blob=new Blob([JSON.stringify(obj,null,2)],{type:'application/json'});
  const a=document.createElement('a');
  a.href=URL.createObjectURL(blob);
  a.download=`curahash_wallet_${addr.slice(0,14)}.json`;
  a.click();
}

async function encryptKeyPair(kp, pubHex, address, pw){
  const pkcs8=new Uint8Array(await crypto.subtle.exportKey('pkcs8',kp.privateKey));
  const salt=crypto.getRandomValues(new Uint8Array(16));
  const iv=crypto.getRandomValues(new Uint8Array(12));
  const baseKey=await crypto.subtle.importKey('raw',new TextEncoder().encode(pw),'PBKDF2',false,['deriveKey']);
  const aesKey=await crypto.subtle.deriveKey({name:'PBKDF2',salt,iterations:200000,hash:'SHA-256'},baseKey,{name:'AES-GCM',length:256},false,['encrypt']);
  const ct=new Uint8Array(await crypto.subtle.encrypt({name:'AES-GCM',iv},aesKey,pkcs8));
  return {version:1,address,pubkey_hex:pubHex,kdf:'pbkdf2-sha256-200k',salt_hex:toHex(salt),iv_hex:toHex(iv),ct_hex:toHex(ct)};
}

async function decryptKeystore(ks, pw){
  const baseKey=await crypto.subtle.importKey('raw',new TextEncoder().encode(pw),'PBKDF2',false,['deriveKey']);
  const aesKey=await crypto.subtle.deriveKey({name:'PBKDF2',salt:fromHex(ks.salt_hex),iterations:200000,hash:'SHA-256'},baseKey,{name:'AES-GCM',length:256},false,['decrypt']);
  const pkcs8=await crypto.subtle.decrypt({name:'AES-GCM',iv:fromHex(ks.iv_hex)},aesKey,fromHex(ks.ct_hex));
  const priv=await crypto.subtle.importKey('pkcs8',pkcs8,'Ed25519',true,['sign']);
  const pub=await crypto.subtle.importKey('raw',fromHex(ks.pubkey_hex),'Ed25519',true,['verify']);
  return {privateKey:priv, publicKey:pub};
}

function renderVault(){
  const list=getVault();
  const cnt=document.getElementById("vaultCount");
  if(cnt) cnt.textContent=String(list.length);
  const el=document.getElementById("vaultList");
  if(!el) return;
  if(!list.length){
    el.innerHTML='<div class="muted small">Aucun wallet enregistré pour l\'instant.</div>';
    return;
  }
  el.innerHTML=list.map((w,i)=>{
    const isAct=W && W.address===w.address;
    const badge=isAct?'<span class="pill pill-g">● Actif</span>':'<span class="pill pill-b">Enregistré</span>';
    const ksTag=w.keystore?'<span class="pill pill-g">JSON chiffré ✓</span>':'<span class="pill pill-a">Non chiffré</span>';
    return `<div class="vault-item ${isAct?'active':''}">
      <div>
        <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap"><strong>Wallet #${i+1}</strong> ${badge} ${ksTag}</div>
        <div class="mono small" style="color:#94a3b8;margin-top:4px">${w.address}</div>
      </div>
      <div style="display:flex;gap:6px;flex-wrap:wrap">
        ${isAct?'':`<button type="button" class="btn-sm" onclick="activateVaultWallet('${w.address}')">Ouvrir</button>`}
        <button type="button" class="sec btn-sm" onclick="navigator.clipboard.writeText('${w.address}')">Copier</button>
        <button type="button" class="sec btn-sm" onclick="downloadVaultWallet('${w.address}')">Télécharger .json</button>
        <button type="button" class="danger btn-sm" onclick="deleteVaultWallet('${w.address}')">Supprimer</button>
      </div>
    </div>`;
  }).join("");
}

async function activateVaultWallet(addr){
  const list=getVault();
  const item=list.find(x=>x.address===addr);
  if(!item) return;
  if(item.pkcs8_hex){
    const priv=await crypto.subtle.importKey('pkcs8',fromHex(item.pkcs8_hex),'Ed25519',true,['sign']);
    const pub=await crypto.subtle.importKey('raw',fromHex(item.pubkey_hex),'Ed25519',true,['verify']);
    await loadKeyPair({privateKey:priv,publicKey:pub});
    document.getElementById('wMsg').innerHTML='<span style="color:#34d399;font-weight:700">✓ Wallet activé : '+addr+'</span>';
    return;
  }
  if(item.keystore){
    const pwEl=document.getElementById('vaultPw');
    let pw=(pwEl && pwEl.value) ? pwEl.value : prompt('Mot de passe du wallet '+addr.slice(0,16)+'… :');
    if(!pw) return;
    try{
      const kp=await decryptKeystore(item.keystore, pw);
      await loadKeyPair(kp);
      if(pwEl) pwEl.value='';
      document.getElementById('wMsg').innerHTML='<span style="color:#34d399;font-weight:700">✓ Wallet déverrouillé : '+addr+'</span>';
    }catch(e){
      try{
        const kp2=await decryptKeystore(item.keystore, pw.trim());
        await loadKeyPair(kp2);
        if(pwEl) pwEl.value='';
        document.getElementById('wMsg').innerHTML='<span style="color:#34d399;font-weight:700">✓ Wallet déverrouillé : '+addr+'</span>';
      }catch(e2){
        document.getElementById('wMsg').innerHTML='<span style="color:#f87171">Mot de passe incorrect pour '+addr.slice(0,16)+'… (vérifie les majuscules ou importe le bon .json).</span>';
      }
    }
  }
}

async function downloadVaultWallet(addr){
  const list=getVault();
  const item=list.find(x=>x.address===addr);
  if(!item) return;
  if(item.keystore){
    downloadJsonObj(item.keystore, addr);
    return;
  }
  if(item.pkcs8_hex){
    const pw=prompt('Choisis un mot de passe (>= 8 caractères) pour chiffrer et télécharger le .json de '+addr.slice(0,16)+'… :');
    if(!pw||pw.length<8){alert('Mot de passe trop court (8 caractères min).');return;}
    const priv=await crypto.subtle.importKey('pkcs8',fromHex(item.pkcs8_hex),'Ed25519',true,['sign']);
    const pub=await crypto.subtle.importKey('raw',fromHex(item.pubkey_hex),'Ed25519',true,['verify']);
    const ks=await encryptKeyPair({privateKey:priv,publicKey:pub}, item.pubkey_hex, addr, pw);
    upsertVaultEntry({address:addr, pubkey_hex:item.pubkey_hex, keystore:ks});
    downloadJsonObj(ks, addr);
  }
}

function deleteVaultWallet(addr){
  if(!confirm("Supprimer UNIQUEMENT le wallet "+addr+" de ce navigateur ? Assure-toi d'avoir téléchargé son fichier .json avant !")) return;
  localStorage.removeItem(LS_KS_KEY);
  const list=getVault().filter(x=>x.address!==addr);
  saveVault(list);
  if(W && W.address===addr){
    sessionStorage.removeItem(SS_PK_KEY);
    sessionStorage.removeItem(SS_PUB_KEY);
    W=null;
    document.getElementById('walletBox').style.display='none';
    document.getElementById('sendCard').style.display='none';
    if(document.getElementById('histCard'))document.getElementById('histCard').style.display='none';
    document.getElementById('voteCard').style.display='none';
    document.getElementById('labCard').style.display='none';
  }
}

async function saveSessionUnlocked(kp, pubHex) {
  try {
    const pkcs8 = new Uint8Array(await crypto.subtle.exportKey("pkcs8", kp.privateKey));
    sessionStorage.setItem(SS_PK_KEY, toHex(pkcs8));
    sessionStorage.setItem(SS_PUB_KEY, pubHex);
  } catch (e) {}
}

function lockWallet() {
  sessionStorage.removeItem(SS_PK_KEY);
  sessionStorage.removeItem(SS_PUB_KEY);
  W = null;
  location.reload();
}

window.addEventListener("DOMContentLoaded", async () => {
  renderVault();
  const spk = sessionStorage.getItem(SS_PK_KEY);
  const spub = sessionStorage.getItem(SS_PUB_KEY);
  if (spk && spub) {
    try {
      const priv = await crypto.subtle.importKey("pkcs8", fromHex(spk), "Ed25519", true, ["sign"]);
      const pub = await crypto.subtle.importKey("raw", fromHex(spub), "Ed25519", true, ["verify"]);
      await loadKeyPair({privateKey:priv, publicKey:pub});
      return;
    } catch (e) {}
  }
});

async function loadKeyPair(kp){
  const rawPub=new Uint8Array(await crypto.subtle.exportKey('raw',kp.publicKey));
  const addr=b32EncodeBech32m('cura',blake3(rawPub).slice(0,20));
  W={keyPair:kp,pubHex:toHex(rawPub),address:addr,nonce:0,chainId:2};
  document.getElementById('wAddr').textContent=addr;
  document.getElementById('walletBox').style.display='block';
  document.getElementById('sendCard').style.display='block';
  if(document.getElementById('histCard'))document.getElementById('histCard').style.display='block';
  document.getElementById('voteCard').style.display='block';
  document.getElementById('labCard').style.display='block';
  await saveSessionUnlocked(kp, W.pubHex);
  renderVault();
  await refreshBal();
}

async function createWallet(){
  try{
    const kp=await crypto.subtle.generateKey('Ed25519',true,['sign','verify']);
    const rawPub=new Uint8Array(await crypto.subtle.exportKey('raw',kp.publicKey));
    const pubHex=toHex(rawPub);
    const addr=b32EncodeBech32m('cura',blake3(rawPub).slice(0,20));
    const pkcs8=new Uint8Array(await crypto.subtle.exportKey('pkcs8',kp.privateKey));
    // NEVER overwrite previous wallets — always append to vault!
    const pwEl=document.getElementById('vaultPw'); const pw=(pwEl && pwEl.value && pwEl.value.length>=8) ? pwEl.value : prompt('Choisis un mot de passe (>= 8 caractères) pour chiffrer ce nouveau wallet dans ton coffre (ou Annuler pour garder en mémoire locale) :');
    let ks=null;
    if(!pw || pw.length<8){
      document.getElementById('wMsg').innerHTML='<span style="color:#f87171">Mot de passe obligatoire (minimum 8 caractères) pour chiffrer ton wallet en AES-256-GCM.</span>';
      return;
    }
    ks=await encryptKeyPair(kp, pubHex, addr, pw);
    upsertVaultEntry({address:addr, pubkey_hex:pubHex, keystore:ks, created_at:Date.now()});
    await loadKeyPair(kp);
    document.getElementById('wMsg').innerHTML='<span style="color:#34d399;font-weight:700">✓ Nouveau wallet ajouté à ta liste (tes anciens wallets sont intacts !) — clique sur « Télécharger .json » pour le sauvegarder.</span>';
  }catch(e){
    document.getElementById('wMsg').innerHTML='<span style="color:#f87171">Ton navigateur ne supporte pas WebCrypto Ed25519.</span>';
  }
}

async function refreshBal(){
  if(!W)return;
  const d=await fetch('/api/account/'+encodeURIComponent(W.address)).then(r=>r.json());
  W.nonce=d.nonce||0; W.chainId=d.chain_id||2;
  document.getElementById('wBal').textContent=Number(d.balance_cura||0).toFixed(8)+' CURA';
  document.getElementById('wNonce').textContent=W.nonce;
  document.getElementById('wChain').textContent=W.chainId;
  document.getElementById('wPct').textContent=Number(d.testnet_share_pct||0).toFixed(2)+' %';
  refreshTxHistory();
}

let TX_FILTER = 'all';
let TX_CACHE = [];
function setTxFilter(f){
  TX_FILTER = f;
  ['all','in','out','mine'].forEach(k=>{
    const el=document.getElementById('tf_'+k);
    if(el){ el.style.borderColor=(k===f?'#38bdf8':''); el.style.color=(k===f?'#38bdf8':''); }
  });
  renderTxHistory();
}
function fmtTs(ts){
  if(!ts) return 'En attente';
  try{ return new Date(ts*1000).toLocaleString('fr-BE',{day:'2-digit',month:'2-digit',hour:'2-digit',minute:'2-digit',second:'2-digit'}); }catch(e){ return String(ts); }
}
function shortAddr(a){
  if(!a) return '—';
  if(a==='COINBASE') return 'COINBASE (Minage)';
  return a.length>20 ? a.slice(0,12)+'…'+a.slice(-6) : a;
}
async function refreshTxHistory(){
  if(!W) return;
  try{
    const d = await fetch('/api/address/'+encodeURIComponent(W.address)+'/txs').then(r=>r.json());
    window.TX_SUMMARY = d || {};
    TX_CACHE = Array.isArray(d.transactions) ? d.transactions : [];
    renderTxHistory();
  }catch(e){
    const tb=document.getElementById('txHistBody');
    if(tb) tb.innerHTML='<tr><td colspan="7" style="padding:12px;color:#f87171;text-align:center">Erreur chargement historique</td></tr>';
  }
}
function renderTxHistory(){
  const tb = document.getElementById('txHistBody');
  if(!tb || !W) return;
  let totIn=0, totOut=0, cntMine=0;
  const rows = [];
  for(const t of TX_CACHE){
    const isMine = (t.type === 'Coinbase' || t.from === 'COINBASE');
    const isOut = (!isMine && t.from === W.address);
    const isIn = (isMine || (!isMine && t.to === W.address));
    const isSelf = (!isMine && isOut && isIn);
    const amt = Number(t.amount_cura || 0);
    if(isMine) cntMine++;
    if(isIn) totIn += amt;
    if(isOut) totOut += amt;
    const legs = isSelf ? ['in', 'out'] : (isMine ? ['mine'] : (isOut ? ['out'] : ['in']));
    const status = t.status==='mempool'
      ? '<span style="color:#fbbf24">Mempool (en attente)</span>'
      : ('#'+(t.block_height??'—')+' · '+(t.confirmations??0)+' conf.');
    const fee = Number(t.fee_cura||0);
    const txid = String(t.txid||'');
    const txShort = txid.length>18 ? txid.slice(0,10)+'…'+txid.slice(-6) : txid;
    for(const leg of legs){
      if(TX_FILTER==='in' && leg!=='in') continue;
      if(TX_FILTER==='out' && leg!=='out') continue;
      if(TX_FILTER==='mine' && leg!=='mine') continue;
      const badge = leg==='mine'
        ? '<span style="color:#fcd34d;font-weight:700">+ Minage</span>'
        : (leg==='out'
            ? '<span style="color:#f87171;font-weight:700">- Envoyé'+(isSelf?' (soi-même)':'')+'</span>'
            : '<span style="color:#34d399;font-weight:700">+ Reçu'+(isSelf?' (soi-même)':'')+'</span>');
      const peer = leg==='mine' ? 'COINBASE' : (leg==='out' ? (t.to || t.type || '—') : (t.from || '—'));
      const amtHtml = leg==='out'
        ? '<span style="color:#f87171;font-weight:700">-'+amt.toFixed(4)+' CURA</span>'
        : '<span style="color:#34d399;font-weight:700">+'+amt.toFixed(4)+' CURA</span>';
      const showFee = (leg==='out' && fee>0) ? fee.toFixed(4) : '—';
      rows.push('<tr style="border-top:1px solid rgba(148,163,184,.12)">'
        +'<td style="padding:7px 10px;white-space:nowrap;color:#cbd5e1">'+fmtTs(t.timestamp)+'</td>'
        +'<td style="padding:7px 10px;white-space:nowrap">'+badge+'</td>'
        +'<td style="padding:7px 10px;font-family:monospace" title="'+peer+'">'+shortAddr(peer)+'</td>'
        +'<td style="padding:7px 10px;white-space:nowrap;color:#94a3b8">'+status+'</td>'
        +'<td style="padding:7px 10px;text-align:right;white-space:nowrap">'+amtHtml+'</td>'
        +'<td style="padding:7px 10px;text-align:right;color:#94a3b8">'+showFee+'</td>'
        +'<td style="padding:7px 10px;font-family:monospace;cursor:pointer;color:#7dd3fc" title="Cliquer pour copier: '+txid+'" onclick="navigator.clipboard&&navigator.clipboard.writeText(\''+txid+'\')">'+txShort+'</td>'
        +'</tr>');
    }
  }
  const sm = window.TX_SUMMARY || {};
  const finalIn = (sm.total_received_cura != null) ? Number(sm.total_received_cura) : totIn;
  const finalOut = (sm.total_sent_cura != null) ? Number(sm.total_sent_cura) : totOut;
  const finalMine = (sm.total_mining_count != null) ? Number(sm.total_mining_count) : cntMine;
  const elIn=document.getElementById('hTotIn'); if(elIn) elIn.textContent=finalIn.toFixed(4)+' CURA';
  const elOut=document.getElementById('hTotOut'); if(elOut) elOut.textContent=finalOut.toFixed(4)+' CURA';
  const elM=document.getElementById('hCntMine'); if(elM) elM.textContent=String(cntMine)+(finalMine>cntMine ? (' / '+finalMine+' total') : '');
  const elA=document.getElementById('hCntAll'); if(elA) elA.textContent=String(rows.length);
  tb.innerHTML = rows.length ? rows.join('') : '<tr><td colspan="7" style="padding:14px;text-align:center;color:#94a3b8">Aucune transaction dans cette catégorie.</td></tr>';
}

async function exportKeystore(){
  if(!W)return;
  await downloadVaultWallet(W.address);
}

async function importKeystore(ev){
  const f=ev.target.files[0];if(!f)return;
  try{
    const ks=JSON.parse(await f.text());
    const pw=prompt('Mot de passe du Keystore :');if(!pw)return;
    const kp=await decryptKeystore(ks, pw);
    // Append to vault without erasing existing wallets!
    upsertVaultEntry({address:ks.address, pubkey_hex:ks.pubkey_hex, keystore:ks, created_at:Date.now()});
    await loadKeyPair(kp);
    document.getElementById('wMsg').innerHTML='<span style="color:#34d399;font-weight:700">✓ Keystore importé et ajouté à ta liste (anciens wallets conservés) !</span>';
  }catch(e){
    document.getElementById('wMsg').innerHTML='<span style="color:#f87171">Erreur de déchiffrement (mot de passe ou fichier invalide).</span>';
  }
}

async function signAndBroadcast(payload,feeCura,msgEl){
  await refreshBal();
  const feeMol=Math.round(Number(feeCura)*1e8);
  const enc=new TextEncoder();
  const payloadJson=enc.encode(JSON.stringify(payload));
  const msg=blake3(concatBytes([
    enc.encode('CURAHASH_TX_V2'),
    u32le(W.chainId),
    enc.encode(W.address),
    enc.encode(W.pubHex),
    u64le(W.nonce),
    u64le(feeMol),
    payloadJson
  ]));
  const sig=new Uint8Array(await crypto.subtle.sign('Ed25519',W.keyPair.privateKey,msg));
  const tx={chain_id:W.chainId,from:W.address,pubkey_hex:W.pubHex,nonce:W.nonce,fee_mol:feeMol,payload,signature_hex:toHex(sig)};
  const r=await fetch('/rpc',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({id:1,method:'sendtx',params:{tx}})}).then(x=>x.json());
  if(r.error){const sp=document.createElement('span');sp.style.color='#ef4444';sp.textContent='Rejeté: '+String(r.error);msgEl.replaceChildren(sp);}
  else{msgEl.innerHTML='<span style="color:#6ee7b7">Transaction signée et diffusée ! txid='+r.result.txid+'</span>';setTimeout(refreshBal,3000);}
}

async function sendTransfer(){
  const to=document.getElementById('toAddr').value.trim();
  const amt=Math.round(Number(document.getElementById('sendAmt').value)*1e8);
  const fee=document.getElementById('sendFee').value;
  await signAndBroadcast({Transfer:{to,amount_mol:amt}},fee,document.getElementById('sendMsg'));
}
async function validateUploadedPdb(inp){
  const f=inp.files&&inp.files[0];if(!f)return;
  const info=document.getElementById('labPdbInfo');
  info.textContent='Analyse du fichier PDB...';
  try{
    const buf=await f.arrayBuffer();
    const r=await fetch('/api/lab/validate-pdb',{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:buf});
    const j=await r.json();
    if(!j.valid){info.style.color='#f87171';info.textContent='Fichier PDB invalide : '+(j.error||'format non reconnu');return;}
    info.style.color='#34d399';
    info.textContent='PDB valide : '+j.pdb_id+' · '+j.atom_count+' atomes · chaînes ['+(j.chains||[]).join(',')+'] · centre ('+j.center.join(', ')+') · BLAKE3 '+j.blake3_hash.slice(0,16)+'…';
    if(j.pdb_id)document.getElementById('labPdb').value=j.pdb_id;
    if(j.title&&!document.getElementById('labName').value)document.getElementById('labName').value=j.title.slice(0,60);
    document.getElementById('labEmbargo').value='blake3:'+j.blake3_hash;
  }catch(e){info.style.color='#f87171';info.textContent='Erreur validation PDB : '+e.message;}
}
async function sendLabCampaign(){
  const target_id=document.getElementById('labTid').value.trim();
  const name=document.getElementById('labName').value.trim()||'Custom Lab Target';
  const disease=document.getElementById('labDis').value.trim()||'Research Campaign';
  const pdb_reference=document.getElementById('labPdb').value.trim()||'CUSTOM-PDB';
  const embargo=document.getElementById('labEmbargo').value.trim()||(target_id+':'+pdb_reference);
  const pocket_seed_hex=toHex(blake3(new TextEncoder().encode(embargo)));
  const deposit_mol=Math.round(Number(document.getElementById('labDep').value)*1e8);
  await signAndBroadcast({SubmitCampaign:{target_id,name,disease,pdb_reference,pocket_seed_hex,min_affinity_mkcal:-6500,deposit_mol}},0.001,document.getElementById('labMsg'));
}
async function sendVote(){
  const target_id=document.getElementById('voteTarget').value;
  const weight_mol=Math.round(Number(document.getElementById('voteAmt').value)*1e8);
  await signAndBroadcast({VoteCampaign:{target_id,weight_mol}},0.0001,document.getElementById('voteMsg'));
}
</script>
<div id="chContactModal" style="display:none;position:fixed;inset:0;z-index:9999;background:rgba(2,6,23,.78);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;" onclick="if(event.target===this)closeChContact()">
  <div style="background:#0f172a;border:1px solid rgba(56,189,248,.35);border-radius:16px;max-width:480px;width:100%;padding:24px;color:#e2e8f0;box-shadow:0 24px 60px rgba(0,0,0,.6);">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:19px;color:#f8fafc;">Contact CuraHash</h3>
      <button type="button" onclick="closeChContact()" style="background:none;border:none;color:#94a3b8;font-size:22px;cursor:pointer;line-height:1;">&times;</button>
    </div>
    <p style="margin:0 0 14px;font-size:13px;color:#94a3b8;">Laboratoire, chercheur, mineur, opérateur de nœud ou partenaire ? Votre message arrive directement dans notre boîte privée CuraHash.</p>
    <form id="chContactForm" onsubmit="submitChContact(event)" style="display:flex;flex-direction:column;gap:10px;">
      <input type="text" id="chCName" required maxlength="100" placeholder="Votre nom / Name" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="email" id="chCEmail" required maxlength="150" placeholder="Votre email / Your email" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="text" id="chCOrg" maxlength="120" placeholder="Laboratoire / Organisation (optionnel)" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <select id="chCSubject" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
        <option value="Lab / Academic Collaboration">Laboratoire / Recherche scientifique</option>
        <option value="Mining / Node Support">Minage / Opérateur de nœud</option>
        <option value="Exchange / Partnership">Exchange / Partenariat</option>
        <option value="Bug / Security">Bug / Sécurité</option>
        <option value="Other">Autre / Other</option>
      </select>
      <input type="text" id="chCHp" autocomplete="off" tabindex="-1" style="display:none;" aria-hidden="true">
      <textarea id="chCMsg" required rows="4" maxlength="3000" placeholder="Votre message..." style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;resize:vertical;"></textarea>
      <div id="chCStatus" style="font-size:13px;min-height:18px;"></div>
      <button type="submit" id="chCBtn" style="background:linear-gradient(90deg,#06b6d4,#10b981);color:#04111d;font-weight:700;border:none;border-radius:10px;padding:11px 16px;font-size:14px;cursor:pointer;">Envoyer / Send Message</button>
    </form>
  </div>
</div>
<script>
function openChContact(e){if(e)e.preventDefault();var m=document.getElementById('chContactModal');if(m)m.style.display='flex';}
function closeChContact(){var m=document.getElementById('chContactModal');if(m)m.style.display='none';}
async function submitChContact(e){
  e.preventDefault();
  var btn=document.getElementById('chCBtn'), st=document.getElementById('chCStatus');
  btn.disabled=true; st.style.color='#38bdf8'; st.textContent='Envoi en cours...';
  try{
    var r=await fetch('/api/contact',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({
      name:document.getElementById('chCName').value.trim(),
      email:document.getElementById('chCEmail').value.trim(),
      organization:(document.getElementById('chCOrg')?document.getElementById('chCOrg').value.trim():''),
      subject:document.getElementById('chCSubject').value,
      message:document.getElementById('chCMsg').value.trim(),
      website:document.getElementById('chCHp').value
    })});
    var d=await r.json();
    if(r.ok && d.ok){
      st.style.color='#34d399'; st.textContent='Message envoyé avec succès ! Nous vous répondrons rapidement.';
      document.getElementById('chContactForm').reset();
      setTimeout(closeChContact, 1800);
    }else{
      st.style.color='#f87171'; st.textContent=d.error||'Erreur lors de l envoi.';
    }
  }catch(_){st.style.color='#f87171'; st.textContent='Erreur réseau, réessayez.';}
  btn.disabled=false;
}
</script>
<script src="/i18n.js"></script></body></html>"###;

const I18N_JS: &str = r##"(function(){
  const EXACT = {
    "Accueil":"Home","Pool":"Pool","Blocs":"Blocks","Explorateur":"Explorer","Science":"Science","Wallet":"Wallet",
    "Pool de Minage CuraHash (PPLNS + SOLO)":"CuraHash Mining Pool (PPLNS + SOLO)",
    "Pool de Minage":"Mining Pool","Voir les Blocs":"View Blocks","Actualiser":"Refresh",
    "Hashrate Pool (Temps Réel)":"Pool Hashrate (Real-Time)",
    "Molécules 3D testées / sec":"3D molecules screened / sec",
    "Workers Actifs":"Active Workers","Mineurs connectés":"Connected miners",
    "Difficulté Réseau":"Network Difficulty","Cible 1 bloc / 60 s (LWMA)":"Target 1 block / 60s (LWMA)",
    "Blocs Trouvés / Hauteur":"Blocks Found / Height","Récompense : 10 tCURA / bloc":"Reward: 10 tCURA / block",
    "Réseau Global Blockchain":"Global Blockchain Network",
    "Synchronisation P2P…":"P2P syncing…",
    "Mon Tableau de Bord Mineur":"My Miner Dashboard",
    "Recherche par Wallet cura1...":"Lookup by cura1... Wallet",
    "Voir mes stats":"View my stats","Effacer":"Clear",
    "Mon Solde Confirmé":"My Confirmed Balance","Mon Hashrate":"My Hashrate",
    "Ma Part PPLNS":"My PPLNS Share","Estimation / bloc":"Est. / block",
    "Mes Shares (Valides / Rejets)":"My Shares (Valid / Rejected)","Meilleure affinité":"Best affinity",
    "Blocs SOLO Trouvés":"SOLO Blocks Found","Mode de Minage":"Mining Mode",
    "SOLO Direct":"Direct SOLO","Direct Bloc":"Direct Block",
    "Vise la diff. bloc (sans shares PPLNS)":"Targets block diff directly (no PPLNS shares)",
    "Mes Workers":"My Workers","Mes Derniers Paiements Reçus":"My Latest Payouts",
    "Worker":"Worker","Hashrate":"Hashrate","Shares":"Shares","Statut":"Status","Actif":"Active",
    "Bloc":"Block","Type":"Type","Montant":"Amount",
    "Aucun worker actif sur cette adresse.":"No active worker on this address.",
    "Paiements affichés dès le prochain bloc.":"Payouts appear on the next block.",
    "Pot de Listing Exchange · 100 % Transparent On-Chain":"Exchange Listing Treasury · 100% Transparent On-Chain",
    "0 % Premine (Fair-Launch)":"0% Premine (Fair-Launch)",
    "Hashrate Pool en Direct":"Live Pool Hashrate","Historique live (actualisation 5 s)":"Live history (5s refresh)",
    "Workers Connectés sur la Pool":"Connected Pool Workers",
    "Adresse Wallet":"Wallet Address","Diff Share":"Share Diff",
    "Shares (OK / Rejets)":"Shares (Valid / Rejected)","Meilleure Affinité":"Best Affinity",
    "En attente de workers…":"Waiting for workers…",
    "Connecter un Mineur (PPLNS ou SOLO sur la même Pool)":"Connect a Miner (PPLNS or SOLO on the same Pool)",
    "Télécharger Mineur Windows (.exe)":"Download Windows Miner (.exe)",
    "Télécharger Mineur Linux":"Download Linux Miner",
    "Code Source GitHub":"GitHub Source Code","Copier la commande":"Copy command","Copié !":"Copied!",
    "Blocs Minés — Blockchain CuraHash":"Mined Blocks — CuraHash Blockchain",
    "Blocs Minés":"Mined Blocks","Hauteur":"Height","Il y a":"Age","Cible PDB":"PDB Target",
    "Affinité":"Affinity","Difficulté":"Difficulty","Récompense":"Reward","Paiements":"Payouts",
    "Mineur":"Miner","Hash du Bloc":"Block Hash","Retour Pool":"Back to Pool",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer","Rechercher":"Search",
    "Derniers Blocs":"Latest Blocks","Dernières Transactions":"Latest Transactions",
    "Découvertes Scientifiques — CuraHash":"Scientific Discoveries — CuraHash",
    "Web Wallet CuraHash (Non-Custodial)":"CuraHash Web Wallet (Non-Custodial)",
    "Mes Wallets enregistrés":"My Saved Wallets","Ouvrir":"Open","Copier":"Copy",
    "Télécharger .json":"Download .json","Supprimer":"Delete",
    "Actualiser le solde":"Refresh Balance","Envoyer des CURA":"Send CURA",
    "Générer un nouveau Wallet":"Generate New Wallet","Importer un Wallet (.json)":"Import Wallet (.json)",
    "En attente…":"Waiting…","Valides":"Valid","Rejets":"Rejected"
  };

  const PARTIALS = [
    ["Mode SOLO · 100 % (10 tCURA / bloc)","SOLO Mode · 100% (10 tCURA / block)"],
    ["% de frais de la pool officielle sont reversés directement au financement du listing exchange :","% official pool fee goes directly to the public exchange listing treasury:"],
    ["Objectif :","Goal:"],
    ["Part Testnet :","Testnet Share:"],
    ["Blocs Trouvés : PPLNS vs SOLO","Blocks Found: PPLNS vs SOLO"],
    ["Fin du Testnet & Passage Mainnet","Testnet End & Mainnet Launch"],
    ["Objectif : 20 000 blocs · ou 27 janvier 2027 (1 mois)","Target: 20,000 blocks · or Jan 27, 2027 (1 month)"],
    ["Échéance max :","Max deadline:"],
    ["Compteur total exact depuis le bloc #1 (1 paiement = SOLO · multi-paiements = PPLNS)","Exact total count since block #1 (1 payout = SOLO · multi-payout = PPLNS)"],
    ["Blocs PPLNS","PPLNS Blocks"],
    ["Blocs SOLO","SOLO Blocks"],
    ["Réseau (SOLO)","Network (SOLO)"],
    ["Ouvrir mes stats →","Open my stats →"],
    ["Page dédiée","Dedicated Page"],
    ["← Retour à la Pool","← Back to Pool"],
    ["Afficher","Show"],
    ["Dernier :","Latest:"],
    ["Aucun bloc SOLO","No SOLO blocks yet"],
    ["Frais 2 % (Pot de Listing)","2% Fee (Listing Treasury)"],
    ["Part actuelle du Testnet :","Current Testnet Share:"],
    ["1 % du Mainnet redistribué au prorata · Fin du Testnet : 20 000 blocs ou 27 janv. 2027","1% of total Mainnet supply redistributed pro-rata at final snapshot"],
    ["worker(s) connecté(s)","connected worker(s)"],
    ["actif(s)","active"],
    ["nœud(s)","node(s)"],
    ["blocs","blocks"],
    ["bloc","block"],
    ["valides","valid"],
    ["Il y a ",""],
    ["Colle ton adresse cura1... pour voir ton hashrate, tes workers, ton solde et tes paiements","Paste your cura1... address to see your hashrate, workers, balance & payouts"],
    ["Un seul nœud gère simultanément les mineurs PPLNS et SOLO (--solo) — aucun nœud séparé à installer !","One node handles PPLNS and SOLO (--solo) miners simultaneously — no separate node required!"],
    ["Clique sur une adresse pour ouvrir ses stats personnelles","Click any address to open its personal stats"],
    ["Récompense :","Reward:"]
  ];

  const origText = new WeakMap();
  const origPh = new WeakMap();
  let curLang = localStorage.getItem("curahash_lang") || "fr";
  let applying = false;

  function translateStr(s, lang){
    if(lang === "fr") return s;
    const trimmed = s.trim();
    if(!trimmed) return s;
    if(EXACT[trimmed]) return s.replace(trimmed, EXACT[trimmed]);
    let out = s;
    for(const [fr, en] of PARTIALS){
      if(out.includes(fr)) out = out.split(fr).join(en);
    }
    return out;
  }

  let mo = null;
  let moTimer = null;

  function applyLang(lang){
    if(mo) mo.disconnect();
    applying = true;
    curLang = lang;
    localStorage.setItem("curahash_lang", lang);
    document.documentElement.lang = lang;
    const btn = document.getElementById("langBtn");
    if(btn) btn.textContent = (lang === "fr") ? "EN" : "FR";

    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT, null);
    let n;
    while((n = walker.nextNode())){
      const p = n.parentElement;
      if(!p || p.tagName === "SCRIPT" || p.tagName === "STYLE" || p.tagName === "CODE" || p.tagName === "PRE") continue;
      if(!origText.has(n)) origText.set(n, n.nodeValue);
      const base = origText.get(n);
      const next = translateStr(base, lang);
      if(n.nodeValue !== next) n.nodeValue = next;
    }
    document.querySelectorAll("input[placeholder],textarea[placeholder]").forEach(el=>{
      if(!origPh.has(el)) origPh.set(el, el.getAttribute("placeholder")||"");
      const base = origPh.get(el);
      const next = translateStr(base, lang);
      if(el.getAttribute("placeholder") !== next) el.setAttribute("placeholder", next);
    });
    applying = false;
    if(mo && curLang === "en") mo.observe(document.body, {childList:true, subtree:true});
  }

  function init(){
    const btn = document.getElementById("langBtn");
    if(btn){
      btn.onclick = (e)=>{ e.preventDefault(); applyLang(curLang === "fr" ? "en" : "fr"); };
      btn.textContent = (curLang === "fr") ? "EN" : "FR";
    }
    mo = new MutationObserver(()=>{
      if(applying || curLang !== "en") return;
      if(moTimer) clearTimeout(moTimer);
      moTimer = setTimeout(()=>{ moTimer = null; if(curLang === "en") applyLang("en"); }, 180);
    });
    if(curLang === "en") applyLang("en");
  }

  if(document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();
})();
"##;

const THEME_CSS: &str = r###"
@import url('https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700;800&family=JetBrains+Mono:wght@400;500;600;700&display=swap');

:root {
  --bg: #080D18;
  --bg-2: #0D1524;
  --surface: #121E30;
  --surface-2: #17253B;
  --border: #22324B;
  --border-hi: #354D72;
  --blue: #3185FF;
  --cyan: #35D9E8;
  --teal: #14B8A6;
  --green: #32D583;
  --purple: #9B7CFF;
  --amber: #F59E0B;
  --red: #EF4444;
  --text: #F1F5FC;
  --muted: #8B9BB2;
  --muted-2: #64748B;
  --radius: 12px;
  --radius-sm: 8px;
}

*, *::before, *::after { box-sizing: border-box; }
html { scroll-behavior: smooth; }
body {
  margin: 0;
  font-family: 'Inter', system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif;
  font-size: 14px;
  line-height: 1.55;
  background: var(--bg);
  color: var(--text);
  -webkit-font-smoothing: antialiased;
}
a { color: var(--cyan); text-decoration: none; transition: color .15s; }
a:hover { color: #7CEEF8; }
.mono { font-family: 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, monospace; font-variant-numeric: tabular-nums; }
.num { font-variant-numeric: tabular-nums; }
.muted { color: var(--muted); }
.small { font-size: 12.5px; }
.c-blue { color: var(--blue); }
.c-cyan { color: var(--cyan); }
.c-teal { color: var(--teal); }
.c-green { color: var(--green); }
.c-purple { color: var(--purple); }
.c-amber { color: var(--amber); }
.c-red { color: var(--red); }

/* ── Sticky Top Navigation ─────────────────────────────────────────────────── */
.ch-header {
  position: sticky; top: 0; z-index: 50;
  background: rgba(8, 13, 24, 0.90);
  backdrop-filter: blur(16px);
  border-bottom: 1px solid var(--border);
}
.ch-nav {
  max-width: 1320px; margin: 0 auto; padding: 0 24px; height: 64px;
  display: flex; align-items: center; justify-content: space-between; gap: 16px;
}
.ch-brand {
  display: flex; align-items: center; gap: 10px;
  font-weight: 800; font-size: 16px; letter-spacing: -0.02em; color: var(--text);
  flex-shrink: 0;
}
.ch-brand:hover { color: var(--text); }
.ch-brand img { width: 28px; height: 28px; border-radius: 7px; }
.ch-brand-tag {
  font-size: 10.5px; font-weight: 700; letter-spacing: 0.05em; text-transform: uppercase;
  padding: 2px 7px; border-radius: 5px;
  color: var(--cyan); background: rgba(53, 217, 232, 0.10); border: 1px solid rgba(53, 217, 232, 0.25);
}
.ch-links { display: flex; align-items: center; gap: 2px; }
.ch-links a {
  color: var(--muted); font-weight: 500; font-size: 13.5px;
  padding: 7px 11px; border-radius: var(--radius-sm);
  transition: color .15s, background .15s;
}
.ch-links a:hover { color: var(--text); background: var(--surface); }
.ch-links a.active { color: var(--text); background: var(--surface-2); font-weight: 600; }

.ch-nav-right { display: flex; align-items: center; gap: 10px; flex-shrink: 0; }
.ch-net-pill {
  display: inline-flex; align-items: center; gap: 7px;
  padding: 5px 10px; border-radius: 999px;
  background: var(--bg-2); border: 1px solid var(--border);
  font-size: 12px; font-weight: 600; color: var(--muted);
}
.ch-dot { width: 7px; height: 7px; border-radius: 50%; background: var(--green); box-shadow: 0 0 8px rgba(50,213,131,.55); }
.ch-lang {
  display: inline-flex; background: var(--bg-2); border: 1px solid var(--border);
  border-radius: 7px; padding: 2px;
}
.ch-lang-btn {
  background: transparent; border: 0; color: var(--muted); cursor: pointer;
  font-size: 11px; font-weight: 700; padding: 4px 7px; border-radius: 5px;
  transition: background .15s, color .15s;
}
.ch-lang-btn.active { background: var(--surface-2); color: var(--text); }
.ch-nav-burger {
  display: none; background: var(--surface); border: 1px solid var(--border);
  color: var(--text); border-radius: var(--radius-sm); padding: 6px 10px; cursor: pointer; font-size: 16px;
}

/* ── Buttons ───────────────────────────────────────────────────────────────── */
.ch-btn {
  display: inline-flex; align-items: center; justify-content: center; gap: 8px;
  padding: 8px 16px; border-radius: var(--radius-sm);
  font-weight: 600; font-size: 13px; cursor: pointer;
  border: 1px solid var(--border); background: var(--surface); color: var(--text);
  transition: border-color .15s, background .15s, color .15s, box-shadow .15s;
  white-space: nowrap;
}
.ch-btn:hover { border-color: var(--border-hi); background: var(--surface-2); color: var(--text); }
.ch-btn-primary {
  background: var(--blue); border-color: var(--blue); color: #FFFFFF; font-weight: 700;
  box-shadow: 0 2px 12px rgba(49, 133, 255, 0.25);
}
.ch-btn-primary:hover { background: #4C96FF; border-color: #4C96FF; color: #FFFFFF; }
.ch-btn-teal {
  background: rgba(53, 217, 232, 0.12); border-color: rgba(53, 217, 232, 0.35); color: var(--cyan);
}
.ch-btn-teal:hover { background: rgba(53, 217, 232, 0.22); border-color: var(--cyan); color: #BDF6FC; }
.ch-btn-sm { padding: 5px 10px; font-size: 12px; }

/* ── Layout Containers ─────────────────────────────────────────────────────── */
.wrap { max-width: 1320px; margin: 0 auto; padding: 24px 24px 72px; }
.ch-page-head {
  display: flex; align-items: flex-end; justify-content: space-between; gap: 16px; flex-wrap: wrap;
  padding-bottom: 18px; margin-bottom: 20px; border-bottom: 1px solid var(--border);
}
.ch-page-head h1 { margin: 0; font-size: 26px; font-weight: 800; letter-spacing: -0.025em; }
.ch-page-head p { margin: 4px 0 0; color: var(--muted); font-size: 13.5px; }
.ch-section-head {
  display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap;
  margin: 36px 0 16px;
}
.ch-section-head h2 { margin: 0; font-size: 19px; font-weight: 700; letter-spacing: -0.015em; }

/* ── Cards & Grids ─────────────────────────────────────────────────────────── */
.ch-card {
  background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius);
  padding: 20px;
}
.ch-card-head {
  display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap;
  margin-bottom: 14px;
}
.ch-card-title { margin: 0; font-size: 15px; font-weight: 700; letter-spacing: -0.01em; }
.ch-kpi-grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 12px; }
.ch-kpi-grid-5 { grid-template-columns: repeat(5, minmax(0, 1fr)); }
.ch-kpi-grid-6 { grid-template-columns: repeat(6, minmax(0, 1fr)); }
.ch-kpi {
  background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius);
  padding: 15px 17px; display: flex; flex-direction: column; gap: 4px;
  transition: border-color .15s;
}
.ch-kpi:hover { border-color: var(--border-hi); }
.ch-kpi-lbl { font-size: 11px; font-weight: 600; text-transform: uppercase; letter-spacing: 0.05em; color: var(--muted); }
.ch-kpi-val { font-size: 21px; font-weight: 800; letter-spacing: -0.02em; font-variant-numeric: tabular-nums; }
.ch-kpi-sub { font-size: 11.5px; color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

.ch-grid-2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; }
.ch-grid-3 { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 16px; }

/* ── Badges ────────────────────────────────────────────────────────────────── */
.ch-badge {
  display: inline-flex; align-items: center; gap: 5px;
  padding: 2px 8px; border-radius: 6px; font-size: 11px; font-weight: 600;
  border: 1px solid var(--border); background: var(--bg-2); color: var(--muted);
}
.ch-badge-blue { color: #79B4FF; background: rgba(49,133,255,.12); border-color: rgba(49,133,255,.32); }
.ch-badge-cyan { color: var(--cyan); background: rgba(53,217,232,.10); border-color: rgba(53,217,232,.28); }
.ch-badge-teal { color: #2DD4BF; background: rgba(20,184,166,.12); border-color: rgba(20,184,166,.30); }
.ch-badge-green { color: var(--green); background: rgba(50,213,131,.12); border-color: rgba(50,213,131,.30); }
.ch-badge-purple { color: var(--purple); background: rgba(155,124,255,.12); border-color: rgba(155,124,255,.30); }
.ch-badge-amber { color: var(--amber); background: rgba(245,158,11,.12); border-color: rgba(245,158,11,.30); }
.ch-badge-red { color: var(--red); background: rgba(239,68,68,.12); border-color: rgba(239,68,68,.30); }

/* ── Inputs, Tabs & Code Boxes ─────────────────────────────────────────────── */
.ch-input {
  width: 100%; background: var(--bg-2); border: 1px solid var(--border); color: var(--text);
  padding: 9px 12px; border-radius: var(--radius-sm); font-size: 13.5px; outline: none;
  transition: border-color .15s;
}
.ch-input:focus { border-color: var(--blue); }
.ch-search-row { display: flex; gap: 8px; align-items: center; }
.ch-tabs {
  display: inline-flex; background: var(--bg-2); border: 1px solid var(--border);
  border-radius: var(--radius-sm); padding: 3px; gap: 2px;
}
.ch-tab {
  background: transparent; border: 0; color: var(--muted); cursor: pointer;
  padding: 5px 12px; border-radius: 6px; font-size: 12.5px; font-weight: 600;
  transition: background .15s, color .15s;
}
.ch-tab:hover { color: var(--text); }
.ch-tab.active { background: var(--surface-2); color: var(--cyan); }

.ch-code-box {
  position: relative; background: var(--bg-2); border: 1px solid var(--border);
  border-radius: var(--radius-sm); padding: 12px 72px 12px 14px;
  font-family: 'JetBrains Mono', monospace; font-size: 12px; color: #CBD5E1;
  overflow-x: auto; white-space: pre-wrap; word-break: break-all; margin: 8px 0;
}
.ch-copy-btn { position: absolute; top: 8px; right: 8px; }

/* ── Tables ────────────────────────────────────────────────────────────────── */
.ch-table-wrap { overflow-x: auto; border: 1px solid var(--border); border-radius: var(--radius-sm); }
.ch-table { width: 100%; border-collapse: collapse; font-size: 13px; font-variant-numeric: tabular-nums; }
.ch-table th {
  text-align: left; font-size: 11px; font-weight: 600; text-transform: uppercase; letter-spacing: 0.04em;
  color: var(--muted); background: var(--bg-2); padding: 10px 14px; border-bottom: 1px solid var(--border);
  white-space: nowrap;
}
.ch-table th.sortable { cursor: pointer; user-select: none; }
.ch-table th.sortable:hover { color: var(--text); }
.ch-table td { padding: 11px 14px; border-bottom: 1px solid rgba(34, 50, 75, 0.55); vertical-align: middle; }
.ch-table tbody tr:last-child td { border-bottom: 0; }
.ch-table tbody tr:hover td { background: rgba(23, 37, 59, 0.65); }
.ch-table tbody tr.clickable { cursor: pointer; }

/* ── Progress Bar ──────────────────────────────────────────────────────────── */
.ch-progress { width: 100%; height: 7px; border-radius: 999px; background: var(--bg-2); border: 1px solid var(--border); overflow: hidden; }
.ch-progress-bar { height: 100%; background: linear-gradient(90deg, var(--blue), var(--cyan)); border-radius: 999px; transition: width .35s ease; }

/* ── Hero & 3D Molecular Stage ─────────────────────────────────────────────── */
.ch-hero {
  position: relative; border-bottom: 1px solid var(--border); overflow: hidden;
  background: radial-gradient(760px 440px at 78% 18%, rgba(49,133,255,.10), transparent 68%),
              radial-gradient(600px 380px at 14% 75%, rgba(53,217,232,.06), transparent 68%),
              var(--bg);
}
.ch-hero-inner {
  max-width: 1320px; margin: 0 auto; padding: 52px 24px 48px;
  display: grid; grid-template-columns: 1.15fr 0.85fr; gap: 36px; align-items: center;
}
.ch-hero h1 {
  margin: 14px 0 14px; font-size: clamp(32px, 4.1vw, 48px); font-weight: 800;
  line-height: 1.08; letter-spacing: -0.03em; color: var(--text);
}
.ch-hero-sub { font-size: 15.5px; color: var(--muted); max-width: 580px; margin: 0 0 26px; line-height: 1.6; }
.ch-hero-cta { display: flex; gap: 10px; flex-wrap: wrap; }
.ch-mol-stage {
  background: var(--bg-2); border: 1px solid var(--border); border-radius: var(--radius);
  overflow: hidden; position: relative;
  box-shadow: 0 16px 48px rgba(0, 0, 0, 0.35);
}
.ch-mol-canvas { width: 100%; height: 340px; position: relative; background: radial-gradient(circle at 50% 45%, #111E33 0%, #080D18 100%); }
.ch-mol-bar {
  display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap;
  padding: 10px 14px; background: var(--surface); border-top: 1px solid var(--border); font-size: 12px;
}

/* ── 3-Step PoUW Visual ────────────────────────────────────────────────────── */
.ch-step-card {
  background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius);
  padding: 22px; position: relative; transition: border-color .15s;
}
.ch-step-card:hover { border-color: var(--border-hi); }
.ch-step-num {
  display: inline-flex; align-items: center; gap: 8px; margin-bottom: 12px;
  font-family: 'JetBrains Mono', monospace; font-size: 11.5px; font-weight: 700;
  letter-spacing: 0.08em; text-transform: uppercase;
}
.ch-step-card h3 { margin: 0 0 8px; font-size: 16px; font-weight: 700; }
.ch-step-card p { margin: 0; font-size: 13.5px; color: var(--muted); line-height: 1.55; }

/* ── Charts, Modals, Key-Value & Pagination ────────────────────────────────── */
.ch-chart-wrap { width: 100%; height: 220px; position: relative; }
.ch-chart-wrap svg { width: 100%; height: 100%; display: block; }
.ch-modal-bg {
  position: fixed; inset: 0; z-index: 90; background: rgba(4, 8, 16, 0.78);
  backdrop-filter: blur(6px); display: none; align-items: center; justify-content: center; padding: 20px;
}
.ch-modal-bg.open { display: flex; }
.ch-modal {
  background: var(--surface); border: 1px solid var(--border-hi); border-radius: var(--radius);
  max-width: 780px; width: 100%; max-height: 88vh; overflow-y: auto; padding: 22px 24px;
}
.ch-kv-grid { display: grid; grid-template-columns: 165px 1fr; gap: 8px 14px; font-size: 13px; }
.ch-kv-grid .k { color: var(--muted); font-weight: 500; }
.ch-kv-grid .v { color: var(--text); word-break: break-all; }
.ch-pagination { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-top: 14px; flex-wrap: wrap; }

/* ── Footer ────────────────────────────────────────────────────────────────── */
.ch-footer {
  border-top: 1px solid var(--border); background: var(--bg-2); margin-top: 56px;
}
.ch-footer-inner {
  max-width: 1320px; margin: 0 auto; padding: 40px 24px 28px;
  display: grid; grid-template-columns: 1.5fr 1fr 1fr 1fr; gap: 28px;
}
.ch-footer h4 { margin: 0 0 10px; font-size: 12px; font-weight: 700; text-transform: uppercase; letter-spacing: 0.06em; color: var(--text); }
.ch-footer ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 7px; }
.ch-footer li a { color: var(--muted); font-size: 13px; }
.ch-footer li a:hover { color: var(--cyan); }
.ch-footer-bot {
  max-width: 1320px; margin: 0 auto; padding: 14px 24px 22px;
  border-top: 1px solid rgba(34, 50, 75, 0.55);
  display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: 10px;
  font-size: 12px; color: var(--muted-2);
}

/* ── Responsive ────────────────────────────────────────────────────────────── */
@media (max-width: 1080px) {
  .ch-kpi-grid-5, .ch-kpi-grid-6 { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .ch-hero-inner { grid-template-columns: 1fr; padding: 36px 20px; }
  .ch-footer-inner { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}
@media (max-width: 820px) {
  .ch-links {
    display: none; position: absolute; top: 64px; left: 0; right: 0;
    background: var(--bg-2); border-bottom: 1px solid var(--border);
    flex-direction: column; align-items: stretch; padding: 12px 16px; gap: 4px;
  }
  .ch-links.open { display: flex; }
  .ch-nav-burger { display: inline-flex; }
  .ch-net-pill, .ch-nav-cta { display: none; }
  .ch-kpi-grid, .ch-kpi-grid-5, .ch-kpi-grid-6 { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .ch-grid-2, .ch-grid-3 { grid-template-columns: 1fr; }
  .ch-kv-grid { grid-template-columns: 1fr; }
}
@media (max-width: 520px) {
  .wrap { padding: 16px 14px 48px; }
  .ch-nav { padding: 0 14px; }
  .ch-footer-inner { grid-template-columns: 1fr; }
  .ch-mol-canvas { height: 260px; }
}
"###;


#[derive(Deserialize)]
struct ContactPayload {
    name: String,
    email: String,
    #[serde(default)]
    organization: String,
    #[serde(default)]
    subject: String,
    message: String,
    #[serde(default)]
    website: String,
}

static CONTACT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn read_inbox_password() -> Option<String> {
    let txt = std::fs::read_to_string("/var/lib/curahash/inbox_auth.env").ok()?;
    for line in txt.lines() {
        let line = line.trim();
        if let Some(val) = line.strip_prefix("INBOX_PASSWORD=") {
            let v = val.trim().trim_matches('"').trim_matches('\'');
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn verify_inbox_auth(headers: &axum::http::HeaderMap) -> bool {
    let expected = match read_inbox_password() {
        Some(p) => p,
        None => return false,
    };
    let provided = headers
        .get("x-inbox-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if provided.len() != expected.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (a, b) in provided.bytes().zip(expected.bytes()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn load_inbox_records() -> Vec<serde_json::Value> {
    let txt = std::fs::read_to_string("/var/lib/curahash/contact_messages.jsonl").unwrap_or_default();
    let mut out = Vec::new();
    for (idx, line) in txt.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() { continue; }
        if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(line) {
            if let Some(obj) = v.as_object_mut() {
                if !obj.contains_key("id") {
                    let ts = obj.get("ts").and_then(|x| x.as_u64()).unwrap_or(0);
                    obj.insert("id".into(), serde_json::json!(format!("msg_{}_{}", ts, idx)));
                }
                if !obj.contains_key("status") {
                    obj.insert("status".into(), serde_json::json!("unread"));
                }
                if !obj.contains_key("organization") {
                    obj.insert("organization".into(), serde_json::json!(""));
                }
            }
            out.push(v);
        }
    }
    out
}

fn save_inbox_records(records: &[serde_json::Value]) -> std::io::Result<()> {
    let mut buf = String::new();
    for r in records {
        buf.push_str(&r.to_string());
        buf.push('\n');
    }
    let tmp = "/var/lib/curahash/contact_messages.jsonl.tmp";
    std::fs::write(tmp, buf.as_bytes())?;
    std::fs::rename(tmp, "/var/lib/curahash/contact_messages.jsonl")?;
    Ok(())
}

async fn api_contact(Json(p): Json<ContactPayload>) -> impl IntoResponse {
    if !p.website.trim().is_empty() {
        return (axum::http::StatusCode::OK, Json(serde_json::json!({ "ok": true })));
    }
    let name = p.name.trim();
    let email = p.email.trim();
    let org = p.organization.trim();
    let msg = p.message.trim();
    let subject = if p.subject.trim().is_empty() { "General" } else { p.subject.trim() };
    if name.is_empty() || email.is_empty() || !email.contains('@') || msg.len() < 5 {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Veuillez remplir tous les champs valides." })),
        );
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let seq = CONTACT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = format!("msg_{}_{}", ts, seq);
    let record = serde_json::json!({
        "id": id,
        "ts": ts,
        "name": truncate_chars(name, 120),
        "email": truncate_chars(email, 160),
        "organization": truncate_chars(org, 120),
        "subject": truncate_chars(subject, 120),
        "message": truncate_chars(msg, 3000),
        "status": "unread",
    });
    let line = format!("{}\n", record);
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/var/lib/curahash/contact_messages.jsonl")
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));

    let json_str = record.to_string();
    std::thread::spawn(move || {
        use std::io::Write;
        if let Ok(mut child) = std::process::Command::new("python3")
            .arg("/home/aque/curahash/scripts/send_contact_mail.py")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(json_str.as_bytes());
            }
            let _ = child.wait();
        }
    });

    (axum::http::StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

async fn api_inbox_list(headers: axum::http::HeaderMap) -> impl IntoResponse {
    if !verify_inbox_auth(&headers) {
        return (
            axum::http::StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "Mot de passe invalide." })),
        );
    }
    let mut records = load_inbox_records();
    records.sort_by(|a, b| {
        let ta = a.get("ts").and_then(|x| x.as_u64()).unwrap_or(0);
        let tb = b.get("ts").and_then(|x| x.as_u64()).unwrap_or(0);
        tb.cmp(&ta)
    });
    let unread = records.iter().filter(|r| r.get("status").and_then(|x| x.as_str()) == Some("unread")).count();
    (
        axum::http::StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "unread": unread, "total": records.len(), "messages": records })),
    )
}

#[derive(serde::Deserialize)]
struct InboxActionPayload {
    id: String,
    action: String,
}

async fn api_inbox_action(headers: axum::http::HeaderMap, Json(p): Json<InboxActionPayload>) -> impl IntoResponse {
    if !verify_inbox_auth(&headers) {
        return (
            axum::http::StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "Non autorisé." })),
        );
    }
    let mut records = load_inbox_records();
    match p.action.as_str() {
        "delete" => {
            records.retain(|r| r.get("id").and_then(|x| x.as_str()) != Some(p.id.as_str()));
        }
        "read" | "unread" | "archived" => {
            for r in records.iter_mut() {
                if r.get("id").and_then(|x| x.as_str()) == Some(p.id.as_str()) {
                    if let Some(obj) = r.as_object_mut() {
                        obj.insert("status".into(), serde_json::json!(p.action));
                    }
                }
            }
        }
        _ => {
            return (
                axum::http::StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "ok": false, "error": "Action inconnue." })),
            );
        }
    }
    if let Err(e) = save_inbox_records(&records) {
        return (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": format!("Erreur écriture: {}", e) })),
        );
    }
    (axum::http::StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

async fn inbox_page() -> impl IntoResponse {
    html_with_csp(INBOX_HTML)
}

const INBOX_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="robots" content="noindex,nofollow">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Boîte Privée — CuraHash Inbox</title>
<link rel="stylesheet" href="/theme.css">
<style>
  .ib-wrap{max-width:1240px;margin:28px auto;padding:0 18px;}
  .ib-login{max-width:420px;margin:90px auto;background:#0f172a;border:1px solid #22324B;border-radius:16px;padding:28px;box-shadow:0 24px 60px rgba(0,0,0,.5);}
  .ib-grid{display:grid;grid-template-columns:380px 1fr;gap:16px;margin-top:16px;min-height:580px;}
  @media(max-width:900px){.ib-grid{grid-template-columns:1fr;}}
  .ib-list{background:#0b1220;border:1px solid #1e2d44;border-radius:14px;overflow-y:auto;max-height:72vh;}
  .ib-item{padding:14px 16px;border-bottom:1px solid #172337;cursor:pointer;transition:background .15s;}
  .ib-item:hover{background:#122036;}
  .ib-item.active{background:#162844;border-left:3px solid #35D9E8;}
  .ib-item.unread .ib-subj{font-weight:700;color:#f8fafc;}
  .ib-dot{display:inline-block;width:8px;height:8px;border-radius:50%;background:#35D9E8;margin-right:6px;}
  .ib-pane{background:#0b1220;border:1px solid #1e2d44;border-radius:14px;padding:24px;display:flex;flex-direction:column;gap:14px;}
  .ib-meta{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:10px;background:#0f1a2e;border:1px solid #1e2d44;border-radius:10px;padding:12px 14px;font-size:13px;}
  .ib-body{white-space:pre-wrap;line-height:1.65;color:#e2e8f0;background:#080e1a;border:1px solid #172337;border-radius:10px;padding:18px;font-size:14px;min-height:200px;}
  .ib-actions{display:flex;flex-wrap:wrap;gap:8px;}
</style>
</head>
<body>
<header class="ch-nav">
  <div class="ch-nav-in">
    <a class="ch-brand" href="/"><img src="/logo.svg" alt="CuraHash"><span>CuraHash</span><span class="ch-tag">PRIVATE INBOX</span></a>
    <div class="ch-links">
      <a href="/">Accueil</a>
      <a href="/science">Science</a>
      <a href="/research-observatory">Observatory</a>
      <a href="/pool">Minage</a>
    </div>
    <div class="ch-nav-cta">
      <button class="ch-btn ch-btn-ghost" id="btnLogout" style="display:none" onclick="logoutInbox()">Déconnexion</button>
    </div>
  </div>
</header>

<div id="loginView" class="ib-login">
  <h2 style="margin:0 0 8px;font-size:20px;">Boîte de Réception Privée</h2>
  <p class="muted small" style="margin:0 0 18px;">Accès réservé au fondateur CuraHash — messages laboratoires, partenaires et support.</p>
  <form onsubmit="doLogin(event)" style="display:flex;flex-direction:column;gap:12px;">
    <input type="password" id="ibPass" required placeholder="Mot de passe privé..." style="background:#080e1a;border:1px solid #334155;border-radius:10px;padding:11px 14px;color:#f8fafc;font-size:14px;">
    <div id="ibLoginErr" class="small" style="color:#f87171;min-height:18px;"></div>
    <button type="submit" class="ch-btn ch-btn-primary">Ouvrir ma boîte privée</button>
  </form>
</div>

<main id="appView" class="ib-wrap" style="display:none;">
  <div style="display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:12px;">
    <div>
      <h1 style="margin:0;font-size:24px;">Boîte Privée CuraHash <span class="ch-badge ch-badge-cyan" id="ibUnreadBadge">0 non lu</span></h1>
      <p class="muted small" style="margin:4px 0 0;">Tous les messages envoyés via le bouton Contact de curahash.be arrivent ici en temps réel.</p>
    </div>
    <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
      <input type="search" id="ibSearch" oninput="renderList()" placeholder="Rechercher nom, labo, email..." style="background:#0b1220;border:1px solid #22324B;border-radius:9px;padding:8px 12px;color:#f8fafc;font-size:13px;min-width:220px;">
      <button class="ch-btn ch-btn-ghost" onclick="loadInbox()">Actualiser ↻</button>
    </div>
  </div>

  <div class="ch-tabs" style="margin-top:14px;" id="ibTabs">
    <button class="ch-tab active" onclick="setFilter('all',this)">Tous</button>
    <button class="ch-tab" onclick="setFilter('unread',this)">Non lus</button>
    <button class="ch-tab" onclick="setFilter('read',this)">Lus</button>
    <button class="ch-tab" onclick="setFilter('archived',this)">Archivés</button>
  </div>

  <div class="ib-grid">
    <div class="ib-list" id="ibList"><div class="muted small" style="padding:20px;">Chargement…</div></div>
    <div class="ib-pane" id="ibPane"><div class="muted" style="margin:auto;">Sélectionnez un message à gauche pour le lire.</div></div>
  </div>
</main>

<script>
let ibToken = sessionStorage.getItem('cura_inbox_token') || '';
let ibMsgs = [];
let ibFilter = 'all';
let ibSelectedId = null;

function esc(s){return String(s||'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));}

async function doLogin(e){
  e.preventDefault();
  const pw = document.getElementById('ibPass').value.trim();
  const err = document.getElementById('ibLoginErr');
  err.textContent = '';
  const r = await fetch('/api/inbox', {headers:{'X-Inbox-Token': pw}});
  if(r.ok){
    ibToken = pw;
    sessionStorage.setItem('cura_inbox_token', pw);
    showApp();
    loadInbox();
  } else {
    err.textContent = 'Mot de passe incorrect.';
  }
}

function logoutInbox(){
  ibToken = '';
  sessionStorage.removeItem('cura_inbox_token');
  document.getElementById('appView').style.display = 'none';
  document.getElementById('btnLogout').style.display = 'none';
  document.getElementById('loginView').style.display = 'block';
  document.getElementById('ibPass').value = '';
}

function showApp(){
  document.getElementById('loginView').style.display = 'none';
  document.getElementById('appView').style.display = 'block';
  document.getElementById('btnLogout').style.display = 'inline-flex';
}

function setFilter(f, btn){
  ibFilter = f;
  document.querySelectorAll('#ibTabs .ch-tab').forEach(b=>b.classList.remove('active'));
  if(btn) btn.classList.add('active');
  renderList();
}

async function loadInbox(){
  if(!ibToken) return;
  const r = await fetch('/api/inbox', {headers:{'X-Inbox-Token': ibToken}});
  if(r.status === 401){ logoutInbox(); return; }
  const d = await r.json();
  ibMsgs = d.messages || [];
  const u = d.unread || 0;
  document.getElementById('ibUnreadBadge').textContent = u + (u>1 ? ' non lus' : ' non lu');
  renderList();
  if(ibSelectedId){
    const cur = ibMsgs.find(m=>m.id===ibSelectedId);
    if(cur) renderPane(cur);
  }
}

function renderList(){
  const q = (document.getElementById('ibSearch').value||'').toLowerCase().trim();
  const rows = ibMsgs.filter(m=>{
    if(ibFilter !== 'all' && m.status !== ibFilter) return false;
    if(ibFilter === 'all' && m.status === 'archived') return false;
    if(!q) return true;
    return [m.name,m.email,m.organization,m.subject,m.message].join(' ').toLowerCase().includes(q);
  });
  const el = document.getElementById('ibList');
  if(!rows.length){
    el.innerHTML = '<div class="muted small" style="padding:24px;text-align:center;">Aucun message dans cette vue.</div>';
    return;
  }
  el.innerHTML = rows.map(m=>{
    const dt = m.ts ? new Date(m.ts*1000).toLocaleString('fr-BE',{day:'2-digit',month:'2-digit',hour:'2-digit',minute:'2-digit'}) : '';
    const isUnread = m.status === 'unread';
    const isAct = m.id === ibSelectedId;
    return `<div class="ib-item ${isUnread?'unread':''} ${isAct?'active':''}" onclick="selectMsg('${esc(m.id)}')">
      <div style="display:flex;justify-content:space-between;gap:8px;align-items:center;">
        <span class="ib-subj" style="font-size:14px;">${isUnread?'<span class="ib-dot"></span>':''}${esc(m.name)}</span>
        <span class="muted" style="font-size:11px;">${dt}</span>
      </div>
      <div class="small" style="color:#38bdf8;margin-top:2px;">${esc(m.subject)}${m.organization ? ' · '+esc(m.organization) : ''}</div>
      <div class="muted small" style="margin-top:4px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(m.message)}</div>
    </div>`;
  }).join('');
}

async function selectMsg(id){
  ibSelectedId = id;
  const m = ibMsgs.find(x=>x.id===id);
  if(!m) return;
  renderPane(m);
  if(m.status === 'unread'){
    await doAction(id, 'read', true);
  } else {
    renderList();
  }
}

function renderPane(m){
  const dt = m.ts ? new Date(m.ts*1000).toLocaleString('fr-BE') : '—';
  const mailto = 'mailto:' + encodeURIComponent(m.email) + '?subject=' + encodeURIComponent('Re: ' + (m.subject||'CuraHash'));
  document.getElementById('ibPane').innerHTML = `
    <div style="display:flex;justify-content:space-between;align-items:flex-start;gap:12px;flex-wrap:wrap;">
      <div>
        <h2 style="margin:0;font-size:20px;">${esc(m.subject)}</h2>
        <div class="small muted" style="margin-top:4px;">Reçu le ${dt}</div>
      </div>
      <span class="ch-badge ${m.status==='unread'?'ch-badge-cyan':m.status==='archived'?'':'ch-badge-green'}">${esc(m.status.toUpperCase())}</span>
    </div>
    <div class="ib-meta">
      <div><span class="muted">Expéditeur :</span><br><strong>${esc(m.name)}</strong></div>
      <div><span class="muted">Email :</span><br><strong class="mono">${esc(m.email)}</strong></div>
      <div><span class="muted">Labo / Organisation :</span><br><strong>${esc(m.organization||'—')}</strong></div>
    </div>
    <div class="ib-body">${esc(m.message)}</div>
    <div class="ib-actions">
      <a class="ch-btn ch-btn-primary" href="${mailto}">Répondre par email ↗</a>
      <button class="ch-btn ch-btn-ghost" onclick="navigator.clipboard.writeText('${esc(m.email)}');this.textContent='Email copié ✓';setTimeout(()=>this.textContent='Copier email',1500)">Copier email</button>
      ${m.status!=='unread' ? `<button class="ch-btn ch-btn-ghost" onclick="doAction('${esc(m.id)}','unread')">Marquer non lu</button>` : `<button class="ch-btn ch-btn-ghost" onclick="doAction('${esc(m.id)}','read')">Marquer lu</button>`}
      ${m.status!=='archived' ? `<button class="ch-btn ch-btn-ghost" onclick="doAction('${esc(m.id)}','archived')">Archiver</button>` : `<button class="ch-btn ch-btn-ghost" onclick="doAction('${esc(m.id)}','read')">Désarchiver</button>`}
      <button class="ch-btn ch-btn-ghost" style="color:#f87171;border-color:rgba(248,113,113,.35);" onclick="if(confirm('Supprimer définitivement ce message ?'))doAction('${esc(m.id)}','delete')">Supprimer</button>
    </div>`;
}

async function doAction(id, action, silent){
  const r = await fetch('/api/inbox/action', {
    method:'POST',
    headers:{'Content-Type':'application/json','X-Inbox-Token': ibToken},
    body: JSON.stringify({id, action})
  });
  if(r.ok){
    if(action === 'delete' && ibSelectedId === id){
      ibSelectedId = null;
      document.getElementById('ibPane').innerHTML = '<div class="muted" style="margin:auto;">Message supprimé.</div>';
    }
    await loadInbox();
  } else if(!silent) {
    alert('Erreur action.');
  }
}

if(ibToken){ showApp(); loadInbox(); }
setInterval(()=>{ if(ibToken) loadInbox(); }, 30000);
</script>
</body>
</html>
"###;


const OBSERVATORY_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Research Observatory — CuraHash MolHash-V3</title>
<link rel="stylesheet" href="/theme.css">
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-brand-tag">Testnet</span>
    </a>
    <div class="ch-links" id="chNavLinks"><a href="/" class="">Accueil</a><a href="/pool" class="">Minage</a><a href="/blocks" class="">Blocs</a><a href="/explorer" class="">Explorateur</a><a href="/science" class="">Science</a><a href="/research-observatory" class="active">Observatory</a><a href="/wallet" class="">Wallet</a><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Docs</a><a href="#contact" onclick="openChContact(event)">Contact</a></div>
    <div class="ch-nav-right">
      <div class="ch-net-pill" id="chNetPill"><span class="ch-dot"></span><span class="mono" id="chNavHeight">Testnet Live</span></div>
      <a class="ch-btn ch-btn-primary ch-nav-cta" href="/pool">Start Mining</a>
      <button class="ch-nav-burger" aria-label="Menu" onclick="document.getElementById('chNavLinks').classList.toggle('open')">&#9776;</button>
    </div>
  </nav>
</header>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin-bottom:6px">
        <span class="ch-badge ch-badge-purple mono">ENGINE VERSION: MOLHASH-V3</span>
        <span class="ch-badge ch-badge-green">Public Testnet V3 (Isolated from V2)</span>
        <span class="ch-badge mono" id="obsSync">Dernière synchro : —</span>
      </div>
      <h1>CuraHash Research Observatory</h1>
      <p>Indicateurs scientifiques et réseau en temps réel (100 % issus des APIs publiques en lecture seule · zéro compteur fictif)</p>
    </div>
    <div style="display:flex;gap:8px;flex-wrap:wrap">
      <button class="ch-btn ch-btn-sm" type="button" onclick="loadObservatory()">Actualiser</button>
      <a class="ch-btn ch-btn-teal ch-btn-sm" href="/science">Scientific Explorer →</a>
    </div>
  </div>

  <div id="obsErr" class="ch-card" style="display:none;border-color:rgba(248,113,113,.55);background:rgba(248,113,113,.08);margin-bottom:16px">
    <strong>API temporairement indisponible :</strong> impossible de récupérer les statistiques en direct. Aucune valeur fictive n'est affichée.
  </div>

  <!-- 10 Required Live Indicators -->
  <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:12px">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blockchain Height</div><div class="ch-kpi-val" id="oHeight">—</div><div class="ch-kpi-sub" id="oSeason">Saison : —</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Active Miners</div><div class="ch-kpi-val" id="oMiners">—</div><div class="ch-kpi-sub">Adresses uniques</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Active Workers</div><div class="ch-kpi-val c-blue" id="oWorkers">—</div><div class="ch-kpi-sub" id="oHash">Hashrate : —</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Active Nodes</div><div class="ch-kpi-val c-cyan" id="oNodes">—</div><div class="ch-kpi-sub" id="oPeers">Peers : —</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Total Blocks</div><div class="ch-kpi-val" id="oBlocks">—</div><div class="ch-kpi-sub">Blocs ≠ molécules certifiées</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Molecular Candidates Examined</div><div class="ch-kpi-val c-cyan" id="oTotMol">—</div><div class="ch-kpi-sub">Analysés par Vina 1.2.7</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">CERTIFIED_IN_SILICO</div><div class="ch-kpi-val c-green" id="oCertMol">—</div><div class="ch-kpi-sub">Validation computationnelle</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Candidates Rejected / Non-Cert.</div><div class="ch-kpi-val" style="color:#fbbf24" id="oRejMol">—</div><div class="ch-kpi-sub">Filtrage strict V3</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Targets Homologated</div><div class="ch-kpi-val c-purple" id="oTargets">10 / 10</div><div class="ch-kpi-sub">+ 10/10 Onco &amp; Neuro HOLO</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Current Engine Version</div><div class="ch-kpi-val c-purple mono" style="font-size:18px" id="oEngine">—</div><div class="ch-kpi-sub">Testnet V3 isolé de V2</div></div>
  </div>

  <!-- Charts Row 1: Cumulative Evolution + Certification Breakdown -->
  <div class="ch-grid-2" style="margin-top:20px">
    <section class="ch-card">
      <div class="ch-card-head">
        <h2 class="ch-card-title">Évolution des Molécules Examinées &amp; Certifiées</h2>
        <span class="small muted">Horodatage réel <code>certified_at</code></span>
      </div>
      <div id="chartEvolution" style="min-height:220px"></div>
    </section>

    <section class="ch-card">
      <div class="ch-card-head">
        <h2 class="ch-card-title">Répartition par Statut Scientifique</h2>
        <span class="small muted">In-silico ≠ activité biologique</span>
      </div>
      <div id="chartStatus" style="min-height:220px"></div>
    </section>
  </div>

  <!-- Charts Row 2: Distribution by Target PDB -->
  <section class="ch-card" style="margin-top:20px">
    <div class="ch-card-head">
      <h2 class="ch-card-title">Répartition par Cible PDB (Certifiées vs Examinées)</h2>
      <span class="small muted">Données en direct de <code>/api/certified</code></span>
    </div>
    <div id="chartTargets"></div>
  </section>

  <!-- Recent Scientific Results History -->
  <section class="ch-card" style="margin-top:20px">
    <div class="ch-card-head">
      <h2 class="ch-card-title">Historique Récent des Certifications (In-Silico)</h2>
      <a class="small" href="/science">Ouvrir le catalogue complet →</a>
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table" style="font-size:12.5px">
        <thead><tr><th>Date</th><th>Candidate ID</th><th>Cible PDB</th><th>Famille</th><th>Vina</th><th>Vinardo</th><th>Statut</th></tr></thead>
        <tbody id="obsHistory"><tr><td colspan="7" class="muted">Chargement…</td></tr></tbody>
      </table>
    </div>
  </section>

  <p class="small muted" style="margin-top:16px;text-align:center">
    Les blocs minés, les molécules générées et les candidats <code>CERTIFIED_IN_SILICO</code> sont des grandeurs distinctes. Computational predictions are not proof of biological activity. Experimental validation is required.
  </p>
</main>

<script>
function fmtHash(h){
  if(!h || h<=0) return '—';
  if(h>=1e9) return (h/1e9).toFixed(2)+' G/s';
  if(h>=1e6) return (h/1e6).toFixed(2)+' M/s';
  if(h>=1e3) return (h/1e3).toFixed(1)+' k/s';
  return h.toFixed(0)+' /s';
}
function renderEvolutionSvg(mols){
  const el = document.getElementById('chartEvolution');
  const dated = mols.filter(m=>m.certified_at>0).sort((a,b)=>a.certified_at-b.certified_at);
  if(dated.length < 2){ el.innerHTML = '<div class="muted small">Pas assez de points horodatés.</div>'; return; }
  const W=520, H=200, P=32;
  const n = dated.length;
  let cTot=0, cPass=0;
  const ptsTot=[], ptsPass=[];
  dated.forEach((m,i)=>{
    cTot++;
    if(m.lab_certified || m.insilico_validated) cPass++;
    const x = P + (i/(n-1))*(W-2*P);
    const yT = H-P - (cTot/n)*(H-2*P);
    const yP = H-P - (cPass/n)*(H-2*P);
    ptsTot.push(`${x.toFixed(1)},${yT.toFixed(1)}`);
    ptsPass.push(`${x.toFixed(1)},${yP.toFixed(1)}`);
  });
  const d0 = new Date(dated[0].certified_at*1000).toLocaleDateString();
  const d1 = new Date(dated[n-1].certified_at*1000).toLocaleDateString();
  el.innerHTML = `<svg viewBox="0 0 ${W} ${H}" style="width:100%;height:210px;display:block">
    <line x1="${P}" y1="${H-P}" x2="${W-P}" y2="${H-P}" stroke="rgba(148,163,184,.25)"/>
    <line x1="${P}" y1="${P}" x2="${P}" y2="${H-P}" stroke="rgba(148,163,184,.25)"/>
    <polyline fill="none" stroke="#38bdf8" stroke-width="2.2" points="${ptsTot.join(' ')}"/>
    <polyline fill="none" stroke="#32d583" stroke-width="2.4" points="${ptsPass.join(' ')}"/>
    <text x="${P}" y="${H-10}" fill="#94a3b8" font-size="11">${d0}</text>
    <text x="${W-P}" y="${H-10}" fill="#94a3b8" font-size="11" text-anchor="end">${d1}</text>
    <text x="${P+6}" y="${P+10}" fill="#38bdf8" font-size="11">Examinées (${cTot})</text>
    <text x="${P+125}" y="${P+10}" fill="#32d583" font-size="11">CERTIFIED_IN_SILICO (${cPass})</text>
  </svg>`;
}
function renderStatusBars(mols){
  const el = document.getElementById('chartStatus');
  const tot = mols.length || 1;
  const cert = mols.filter(m=>m.lab_certified || m.insilico_validated).length;
  const rej = mols.length - cert;
  const exp = mols.filter(m=>m.experimentally_confirmed).length;
  const items = [
    ['CERTIFIED_IN_SILICO', cert, '#32d583'],
    ['DOCK_PASS / Non certifiées strict', rej, '#fbbf24'],
    ['EXPERIMENTALLY_CONFIRMED (wet-lab)', exp, '#a78bfa'],
  ];
  el.innerHTML = items.map(([lbl,val,col])=>{
    const pct = (val/tot*100).toFixed(1);
    return `<div style="margin-bottom:14px">
      <div style="display:flex;justify-content:space-between;font-size:12.5px;margin-bottom:4px">
        <span class="mono">${lbl}</span><strong>${val} (${pct}%)</strong>
      </div>
      <div style="height:10px;border-radius:999px;background:rgba(148,163,184,.14);overflow:hidden">
        <div style="height:100%;width:${pct}%;background:${col};border-radius:999px"></div>
      </div>
    </div>`;
  }).join('');
}
function renderTargetBars(mols){
  const el = document.getElementById('chartTargets');
  const map = {};
  mols.forEach(m=>{
    const k = (m.pdb_id||m.pdb||m.target_id||'—').toUpperCase();
    if(!map[k]) map[k] = {tot:0, pass:0};
    map[k].tot++;
    if(m.lab_certified || m.insilico_validated) map[k].pass++;
  });
  const arr = Object.entries(map).sort((a,b)=>b[1].tot-a[1].tot);
  const maxT = arr.length ? arr[0][1].tot : 1;
  el.innerHTML = arr.map(([pdb, v])=>{
    const wT = (v.tot/maxT*100).toFixed(1);
    const wP = (v.pass/maxT*100).toFixed(1);
    return `<div style="display:grid;grid-template-columns:72px 1fr 120px;gap:10px;align-items:center;margin-bottom:8px;font-size:12.5px">
      <a class="mono" href="/science" style="font-weight:700">${pdb}</a>
      <div style="height:12px;border-radius:999px;background:rgba(148,163,184,.12);position:relative;overflow:hidden">
        <div style="position:absolute;inset:0 auto 0 0;width:${wT}%;background:rgba(56,189,248,.38);border-radius:999px"></div>
        <div style="position:absolute;inset:0 auto 0 0;width:${wP}%;background:#32d583;border-radius:999px"></div>
      </div>
      <span class="mono small" style="text-align:right"><strong class="c-green">${v.pass}</strong> / ${v.tot}</span>
    </div>`;
  }).join('') || '<div class="muted small">Aucune donnée disponible.</div>';
}
async function loadObservatory(){
  const errEl = document.getElementById('obsErr');
  try {
    const [infoR, certR] = await Promise.all([fetch('/api/info'), fetch('/api/certified')]);
    if(!infoR.ok || !certR.ok) throw new Error('HTTP error');
    const info = await infoR.json();
    const cert = await certR.json();
    errEl.style.display = 'none';
    const mols = cert.molecules || [];
    const certCnt = Number(cert.lab_certified ?? mols.filter(m=>m.lab_certified||m.insilico_validated).length);
    const totCnt = Number(cert.count ?? mols.length);
    const rejCnt = Math.max(0, totCnt - certCnt);
    const net = info.network || {};
    document.getElementById('obsSync').textContent = 'Synchro : ' + new Date().toLocaleTimeString();
    document.getElementById('chNavHeight').textContent = 'Block #' + Number(info.height||0).toLocaleString();
    document.getElementById('oHeight').textContent = '#' + Number(info.height||0).toLocaleString();
    document.getElementById('oSeason').textContent = 'Saison : ' + (info.active_season || '—');
    document.getElementById('oMiners').textContent = net.total_miners ?? '—';
    document.getElementById('oWorkers').textContent = net.total_workers ?? info.pool?.active_workers ?? '—';
    document.getElementById('oHash').textContent = 'Hashrate : ' + fmtHash(net.total_hashrate_lps);
    document.getElementById('oNodes').textContent = net.total_nodes ?? '—';
    document.getElementById('oPeers').textContent = 'Peers : ' + (info.peers ?? '—');
    document.getElementById('oBlocks').textContent = Number(info.height||0).toLocaleString();
    document.getElementById('oTotMol').textContent = totCnt.toLocaleString();
    document.getElementById('oCertMol').textContent = certCnt.toLocaleString();
    document.getElementById('oRejMol').textContent = rejCnt.toLocaleString();
    document.getElementById('oEngine').textContent = info.algorithm || 'MolHash-V3';

    renderEvolutionSvg(mols);
    renderStatusBars(mols);
    renderTargetBars(mols);

    const recent = [...mols].sort((a,b)=>(b.certified_at||0)-(a.certified_at||0)).slice(0, 20);
    document.getElementById('obsHistory').innerHTML = recent.map(m=>{
      const dt = m.certified_at ? new Date(m.certified_at*1000).toLocaleString() : '—';
      const st = (m.lab_certified||m.insilico_validated)
        ? '<span class="ch-badge ch-badge-green">CERTIFIED_IN_SILICO</span>'
        : '<span class="ch-badge">DOCK_PASS</span>';
      return `<tr>
        <td class="small muted">${dt}</td>
        <td class="mono small"><a href="/science?id=${encodeURIComponent(m.ligand_hash||'')}">${(m.ligand_hash||'—').slice(0,12)}</a></td>
        <td class="mono"><strong>${m.pdb_id||m.pdb||m.target_id||'—'}</strong></td>
        <td>${m.scaffold||'—'}</td>
        <td class="mono c-cyan">${m.vina_kcal!=null?Number(m.vina_kcal).toFixed(2):'—'}</td>
        <td class="mono">${m.vinardo_kcal!=null?Number(m.vinardo_kcal).toFixed(2):'—'}</td>
        <td>${st}</td>
      </tr>`;
    }).join('') || '<tr><td colspan="7" class="muted">Aucun résultat.</td></tr>';
  } catch (e) {
    errEl.style.display = 'block';
  }
}
loadObservatory();
setInterval(loadObservatory, 30000);
</script>

<div id="chContactModal" style="display:none;position:fixed;inset:0;z-index:9999;background:rgba(2,6,23,.78);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;" onclick="if(event.target===this)closeChContact()">
  <div style="background:#0f172a;border:1px solid rgba(56,189,248,.35);border-radius:16px;max-width:480px;width:100%;padding:24px;color:#e2e8f0;box-shadow:0 24px 60px rgba(0,0,0,.6);">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:19px;color:#f8fafc;">Contact CuraHash</h3>
      <button type="button" onclick="closeChContact()" style="background:none;border:none;color:#94a3b8;font-size:22px;cursor:pointer;line-height:1;">&times;</button>
    </div>
    <p style="margin:0 0 14px;font-size:13px;color:#94a3b8;">Laboratoire, chercheur, mineur, opérateur de nœud ou partenaire ? Votre message arrive directement dans notre boîte privée CuraHash.</p>
    <form id="chContactForm" onsubmit="submitChContact(event)" style="display:flex;flex-direction:column;gap:10px;">
      <input type="text" id="chCName" required maxlength="100" placeholder="Votre nom / Name" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="email" id="chCEmail" required maxlength="150" placeholder="Votre email / Your email" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <input type="text" id="chCOrg" maxlength="120" placeholder="Laboratoire / Organisation (optionnel)" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
      <select id="chCSubject" style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;">
        <option value="Lab / Academic Collaboration">Laboratoire / Recherche scientifique</option>
        <option value="Mining / Node Support">Minage / Opérateur de nœud</option>
        <option value="Exchange / Partnership">Exchange / Partenariat</option>
        <option value="Bug / Security">Bug / Sécurité</option>
        <option value="Other">Autre / Other</option>
      </select>
      <input type="text" id="chCHp" autocomplete="off" tabindex="-1" style="display:none;" aria-hidden="true">
      <textarea id="chCMsg" required rows="4" maxlength="3000" placeholder="Votre message..." style="background:#0b1120;border:1px solid #334155;border-radius:8px;padding:10px 12px;color:#f8fafc;font-size:14px;resize:vertical;"></textarea>
      <div id="chCStatus" style="font-size:13px;min-height:18px;"></div>
      <button type="submit" id="chCBtn" style="background:linear-gradient(90deg,#06b6d4,#10b981);color:#04111d;font-weight:700;border:none;border-radius:10px;padding:11px 16px;font-size:14px;cursor:pointer;">Envoyer / Send Message</button>
    </form>
  </div>
</div>
<script>
function openChContact(e){if(e)e.preventDefault();var m=document.getElementById('chContactModal');if(m)m.style.display='flex';}
function closeChContact(){var m=document.getElementById('chContactModal');if(m)m.style.display='none';}
async function submitChContact(e){
  e.preventDefault();
  var btn=document.getElementById('chCBtn'), st=document.getElementById('chCStatus');
  btn.disabled=true; st.style.color='#38bdf8'; st.textContent='Envoi en cours...';
  try{
    var r=await fetch('/api/contact',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({
      name:document.getElementById('chCName').value.trim(),
      email:document.getElementById('chCEmail').value.trim(),
      organization:(document.getElementById('chCOrg')?document.getElementById('chCOrg').value.trim():''),
      subject:document.getElementById('chCSubject').value,
      message:document.getElementById('chCMsg').value.trim(),
      website:document.getElementById('chCHp').value
    })});
    var d=await r.json();
    if(r.ok && d.ok){
      st.style.color='#34d399'; st.textContent='Message envoyé avec succès ! Nous vous répondrons rapidement.';
      document.getElementById('chContactForm').reset();
      setTimeout(closeChContact, 1800);
    }else{
      st.style.color='#f87171'; st.textContent=d.error||'Erreur lors de l envoi.';
    }
  }catch(_){st.style.color='#f87171'; st.textContent='Erreur réseau, réessayez.';}
  btn.disabled=false;
}
</script>

</body>
</html>
"###;
