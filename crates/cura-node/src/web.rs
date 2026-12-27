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
use cura_pouw::{difficulty_to_target, evaluate_candidate, hash_meets_target};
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
        .route("/explorer", get(explorer_page))
        .route("/science", get(science_page))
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
        .route("/rpc", post(handle_rpc))
        .route("/api/account/:address", get(api_account))
        .route("/api/testnet/rewards", get(api_testnet_rewards))
        .route("/api/testnet/rewards.csv", get(api_testnet_rewards_csv))
        .route("/api/certified", get(api_certified))
        .route("/api/certified.sdf", get(api_certified_multi_sdf))
        .route("/api/certified/bundle.json", get(api_certified_fair_bundle))
        .route("/api/certified/:file", get(api_certified_sdf))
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
                "algorithm": "MolHash-V2 (1.07B)",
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
        "sendrawtransaction" => {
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
                    .campaigns
                    .get(&target_id)
                    .ok_or_else(|| anyhow::anyhow!("unknown target"))?
                    .target
                    .clone();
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
                let camp = c
                    .state
                    .campaigns
                    .get(&block.header.target_id)
                    .ok_or_else(|| anyhow::anyhow!("unknown target"))?;
                let cand = evaluate_candidate(&block.header.pow_prefix(), &camp.target, block.header.nonce);
                let ok_aff = cand.affinity_mkcal <= camp.target.min_affinity_mkcal;
                let ok_share = ok_aff && hash_meets_target(&cand.proof_hash, &difficulty_to_target(share_diff.min(block.header.difficulty)));
                let ok_block = ok_aff && hash_meets_target(&cand.proof_hash, &difficulty_to_target(block.header.difficulty));
                (ok_share, ok_block, cand, c.next_difficulty())
            };

            if !is_valid_share {
                st.pool.write().await.record_reject(address, worker);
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

async fn api_network_stats(State(st): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let (total_nodes, total_workers, total_miners, total_hashrate_lps, nodes) = st.p2p.network_summary().await;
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
    let workers: Vec<_> = st.pool.read().await.workers.values().cloned().collect();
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

fn html_with_csp(body: &'static str) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'self'; object-src 'none'; base-uri 'self'"),
        ],
        body,
    )
}


const TESTNET_REWARD_POOL_CURA: f64 = 210_000.0; // 1% of 21M halving supply, capped
const TESTNET_REWARD_MAX_SHARE: f64 = 0.15;      // Max 15% (31,500 CURA) per address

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

async fn index_html() -> impl IntoResponse {
    html_with_csp(SITE_HTML)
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

const MINER_HTML: &str = r#"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CuraHash — Mon Tableau de Bord Mineur</title>
<style>
:root{--bg:#060b16;--card:#0d1628;--border:#1e2f4d;--text:#e6edf7;--muted:#8fa3c0;--teal:#2dd4bf;--blue:#38bdf8;--green:#34d399;--amber:#fbbf24;--red:#f87171}
*{box-sizing:border-box}
body{margin:0;background:radial-gradient(ellipse at top,#0f1f3d 0%,#060b16 60%);color:var(--text);font-family:Inter,system-ui,-apple-system,sans-serif;line-height:1.5;min-height:100vh}
a{color:var(--blue);text-decoration:none}a:hover{text-decoration:underline}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
header{position:sticky;top:0;z-index:20;background:rgba(6,11,22,.88);backdrop-filter:blur(10px);border-bottom:1px solid var(--border)}
nav{max-width:1280px;margin:0 auto;padding:12px 20px;display:flex;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;color:#fff;text-decoration:none}
.brand small{font-weight:600;color:var(--teal);font-size:12px;border:1px solid rgba(45,212,191,.35);padding:2px 7px;border-radius:999px}
.links{display:flex;gap:14px;align-items:center;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:6px 10px;border-radius:8px}
.links a:hover,.links a.active{color:#fff;background:rgba(56,189,248,.12);text-decoration:none}
.wrap{max-width:1280px;margin:0 auto;padding:24px 20px 60px}
.card{background:var(--card);border:1px solid var(--border);border-radius:16px;padding:20px;margin-bottom:18px;box-shadow:0 10px 28px rgba(0,0,0,.3)}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:14px;margin-bottom:18px}
.kpi{background:var(--card);border:1px solid var(--border);border-radius:14px;padding:16px 18px}
.kpi .lbl{font-size:12px;text-transform:uppercase;letter-spacing:.06em;color:var(--muted);font-weight:700}
.kpi .val{font-size:26px;font-weight:800;color:#fff;margin-top:6px}
.kpi .sub{font-size:12px;color:var(--muted);margin-top:4px}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(360px,1fr));gap:18px}
.input-row{display:flex;gap:10px;flex-wrap:wrap}
input[type=text]{flex:1;min-width:260px;background:#081120;border:1px solid var(--border);color:#fff;padding:11px 14px;border-radius:10px;font-size:14px;font-family:ui-monospace,monospace}
.btn{cursor:pointer;border:none;border-radius:10px;padding:10px 16px;font-weight:700;font-size:14px;display:inline-flex;align-items:center;gap:6px}
.btn-primary{background:linear-gradient(135deg,#0ea5e9,#14b8a6);color:#04111d}
.btn-sec{background:#12213b;color:#e6edf7;border:1px solid var(--border)}
.btn-sm{padding:6px 11px;font-size:12px}
.pill{display:inline-block;padding:2px 9px;border-radius:999px;font-size:11px;font-weight:700}
.pill-g{background:rgba(52,211,153,.14);color:#34d399;border:1px solid rgba(52,211,153,.35)}
.pill-b{background:rgba(56,189,248,.14);color:#38bdf8;border:1px solid rgba(56,189,248,.35)}
.pill-a{background:rgba(251,191,36,.15);color:#fbbf24;border:1px solid rgba(251,191,36,.35)}
.pill-r{background:rgba(248,113,113,.15);color:#f87171;border:1px solid rgba(248,113,113,.35)}
.sdot{display:inline-block;width:8px;height:8px;border-radius:50%;margin-right:5px}
.sdot-g{background:#34d399;box-shadow:0 0 8px #34d399}
.tbl-wrap{overflow-x:auto}
table{width:100%;border-collapse:collapse;font-size:13px}
th,td{padding:10px 10px;border-bottom:1px solid rgba(30,47,77,.65);text-align:left}
th{color:var(--muted);font-size:11px;text-transform:uppercase;letter-spacing:.05em}
.muted{color:var(--muted)}.small{font-size:13px}
</style>
</head>
<body>
<header><nav>
  <a class="brand" href="/"><img src="/logo.svg" alt="CuraHash" width="38" height="38" style="border-radius:10px;box-shadow:0 0 16px rgba(45,212,191,.45)">CuraHash <small>Miner</small></a>
  <div class="links">
    <a href="/">Accueil</a>
    <a class="active" href="/pool">Pool</a>
    <a href="/blocks">Blocs</a>
    <a href="/explorer">Explorer</a>
    <a href="/science">Science &amp; Labos</a>
    <a href="/wallet">Web Wallet</a>
    <button type="button" id="langBtn" class="btn btn-sec btn-sm" style="margin-left:6px;padding:5px 10px">EN</button>
  </div>
</nav></header>
<div class="wrap">
  <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;margin-bottom:16px">
    <div>
      <a class="btn btn-sec btn-sm" href="/pool">← Retour à la Pool</a>
      <h1 style="margin:10px 0 2px;font-size:24px">Mon Tableau de Bord Mineur</h1>
      <div class="mono muted small" id="mAddrDisplay">Aucune adresse sélectionnée</div>
    </div>
    <div class="muted small" id="mLive">LIVE · actualisation…</div>
  </div>

  <section class="card" style="padding:14px 18px">
    <div class="input-row">
      <input type="text" id="mAddrInput" placeholder="Colle ton adresse cura1..." onkeydown="if(event.key==='Enter')goAddr()">
      <button class="btn btn-primary" type="button" onclick="goAddr()">Afficher</button>
    </div>
  </section>

  <section class="kpis">
    <div class="kpi"><div class="lbl">Mon Solde Confirmé</div><div class="val" id="myBal" style="color:#34d399">—</div><div class="sub" id="myAir">Part Testnet</div></div>
    <div class="kpi"><div class="lbl">Mon Hashrate</div><div class="val" id="myHash" style="color:#38bdf8">—</div><div class="sub" id="myWkCnt">Workers actifs</div></div>
    <div class="kpi"><div class="lbl" id="myModeLbl">Ma Part PPLNS</div><div class="val" id="mySharePct">—</div><div class="sub" id="myEstBlk">Estimation / bloc</div></div>
    <div class="kpi"><div class="lbl" id="mySharesLbl">Mes Shares (Valides / Rejets)</div><div class="val" id="myShares">—</div><div class="sub" id="myBestAff">Meilleure affinité</div></div>
  </section>

  <div class="grid2">
    <section class="card">
      <h2 style="margin:0 0 12px;font-size:17px">Mes Workers</h2>
      <div class="tbl-wrap"><table><thead><tr><th>Worker</th><th>Hashrate</th><th>Diff Share</th><th>Shares</th><th>Affinité</th><th>Statut</th></tr></thead><tbody id="myWkBody"><tr><td colspan="6" class="muted">Chargement…</td></tr></tbody></table></div>
    </section>
    <section class="card">
      <h2 style="margin:0 0 12px;font-size:17px">Mes Paiements Récents</h2>
      <div class="tbl-wrap"><table><thead><tr><th>Bloc</th><th>Type</th><th>Montant</th></tr></thead><tbody id="myPayBody"><tr><td colspan="3" class="muted">Chargement…</td></tr></tbody></table></div>
    </section>
  </div>
</div>
<script>
function escH(s){return String(s==null?'':s).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));}
function fmtH(v){v=Number(v||0);if(v>=1e9)return (v/1e9).toFixed(2)+' G mol/s';if(v>=1e6)return (v/1e6).toFixed(2)+' M mol/s';if(v>=1e3)return (v/1e3).toFixed(1)+' k mol/s';return v.toFixed(0)+' mol/s';}
function goAddr(){
  const a=document.getElementById('mAddrInput').value.trim();
  if(!a) return;
  localStorage.setItem('curahash_my_addr', a);
  history.replaceState(null,'','/miner?addr='+encodeURIComponent(a));
  loadMiner();
}
async function loadMiner(){
  const a=(new URLSearchParams(location.search).get('addr')||document.getElementById('mAddrInput').value||localStorage.getItem('curahash_my_addr')||'').trim();
  if(!a){document.getElementById('mAddrDisplay').textContent='Entre une adresse cura1... ci-dessus';return;}
  document.getElementById('mAddrInput').value=a;
  document.getElementById('mAddrDisplay').textContent=a;
  try{
    const [bal, txs, info, wks] = await Promise.all([
      fetch('/api/account/'+encodeURIComponent(a)).then(r=>r.json()),
      fetch('/api/address/'+encodeURIComponent(a)+'/txs?limit=25').then(r=>r.json()).catch(()=>({transactions:[]})),
      fetch('/api/info').then(r=>r.json()),
      fetch('/api/pool/workers').then(r=>r.json())
    ]);
    const nowSec=Date.now()/1000;
    const allW=(wks.workers||[]).filter(w=>(nowSec-(w.last_seen||0))<180);
    const mine=allW.filter(w=>w.address===a);
    const mh=mine.reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    const mok=mine.reduce((s,w)=>s+(w.shares_accepted||0),0);
    const mrj=mine.reduce((s,w)=>s+(w.shares_rejected||0),0);
    const bestA=mine.reduce((m,w)=>Math.min(m, Number(w.best_affinity_mkcal||0)), 0);
    const soloOnly=mine.length>0 && mine.every(w=>w.mode==='solo');
    const totH=allW.reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    const sharePct=totH>0?(mh*100/totH):0;
    const bVal=Number(bal.balance_cura||0);
    const totalMinted=Number(info.total_minted_mol||0)/1e8;
    const tnPct=totalMinted>0?(bVal*100/totalMinted):0;
    document.getElementById('myBal').textContent=bVal.toFixed(4)+' tCURA';
    document.getElementById('myAir').textContent='Part Testnet : '+tnPct.toFixed(2)+' % · 1 % Mainnet au prorata';
    document.getElementById('myHash').textContent=fmtH(mh);
    document.getElementById('myWkCnt').textContent=mine.length+' worker(s) actif(s)';
    if(soloOnly){
      document.getElementById('myModeLbl').textContent='Mode SOLO Direct';
      document.getElementById('mySharePct').textContent='100 % / bloc';
      document.getElementById('myEstBlk').textContent='~10.000 tCURA par bloc trouvé';
      document.getElementById('mySharesLbl').textContent='Mode de Soumission';
      document.getElementById('myShares').textContent='SOLO Direct';
    }else{
      document.getElementById('myModeLbl').textContent='Ma Part PPLNS';
      document.getElementById('mySharePct').textContent=sharePct.toFixed(2)+' %';
      document.getElementById('myEstBlk').textContent='~'+(9.8*sharePct/100).toFixed(4)+' tCURA / bloc';
      document.getElementById('mySharesLbl').textContent='Mes Shares (Valides / Rejets)';
      document.getElementById('myShares').textContent=mok+' / '+mrj;
    }
    document.getElementById('myBestAff').textContent='Meilleure affinité : '+(bestA/1000).toFixed(3)+' kcal/mol';
    document.getElementById('myWkBody').innerHTML=mine.length?mine.map(w=>`<tr><td class="mono"><strong>${escH(w.worker)}</strong> <span class="pill ${(w.mode==='solo')?'pill-a':'pill-b'}">${(w.mode||'pplns').toUpperCase()}</span></td><td><strong>${fmtH(w.reported_hashrate_lps)}</strong></td><td class="mono">${(w.mode==='solo')?'Réseau (SOLO)':w.current_share_diff}</td><td>${(w.mode==='solo')?'<span class="pill pill-a">Direct Bloc</span>':('<span class="pill pill-g">'+w.shares_accepted+'</span> <span class="pill '+(w.shares_rejected?'pill-r':'pill-b')+'">'+w.shares_rejected+'</span>')}</td><td class="mono" style="color:#2dd4bf">${((w.best_affinity_mkcal||0)/1000).toFixed(3)} kcal/mol</td><td><span class="sdot sdot-g"></span> Actif</td></tr>`).join(''):'<tr><td colspan="6" class="muted">Aucun worker actif sur cette adresse.</td></tr>';
    const plist=(txs.transactions||txs.txs||txs.items||[]).slice(0,25);
    document.getElementById('myPayBody').innerHTML=plist.length?plist.map(t=>`<tr><td class="mono">#${t.block_height||t.height||'—'}</td><td><span class="pill pill-g">${escH(t.type||t.kind||'Coinbase')}</span></td><td class="mono" style="color:#34d399">+${Number(t.amount_cura||0).toFixed(4)} tCURA</td></tr>`).join(''):'<tr><td colspan="3" class="muted">Paiements affichés dès le prochain bloc.</td></tr>';
    document.getElementById('mLive').textContent='LIVE · '+new Date().toLocaleTimeString();
  }catch(e){console.error(e);}
}
loadMiner(); setInterval(loadMiner, 5000);
</script>
<script src="/i18n.js"></script>
</body>
</html>
"#;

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
    for b in c.blocks.iter().rev() {
        let conf = tip_h.saturating_sub(b.header.height) + 1;
        let bhash = b.header.block_hash_hex();
        for tx in &b.transactions {
            let is_to = match &tx.payload {
                cura_core::TxPayload::Transfer { to, .. } => to == &address,
                _ => false,
            };
            if tx.from == address || is_to {
                history.push(tx_to_json(tx, Some(b.header.height), Some(bhash.clone()), Some(b.header.timestamp), conf, "confirmed"));
            }
        }
        for (idx, p) in b.coinbase_payouts.iter().enumerate() {
            if p.address == address {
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
        if history.len() >= 100 {
            break;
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

const SITE_HTML: &str = r##"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>CuraHash (CURA) — La Blockchain de la Découverte Médicale</title>
<style>
:root{
  --bg:#060d18; --surface:#0c1729; --surface2:#13233d; --border:#1e3557;
  --text:#f1f5f9; --muted:#94a3b8; --teal:#14b8a6; --teal-dark:#2dd4bf;
  --cyan:#38bdf8; --indigo:#818cf8; --amber:#f59e0b; --red:#f87171;
  --shadow:0 12px 36px rgba(0,0,0,.45); --radius:16px;
}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.6;background:radial-gradient(1200px 500px at 85% -10%,rgba(2,132,199,.12),transparent 60%),radial-gradient(900px 450px at 10% 0%,rgba(13,148,136,.10),transparent 55%),var(--bg);color:var(--text)}
a{color:var(--cyan);text-decoration:none}
a:hover{text-decoration:underline}
.wrap{max-width:1180px;margin:0 auto;padding:0 22px 72px}
header{position:sticky;top:0;z-index:30;background:rgba(6,13,24,.88);backdrop-filter:blur(16px);border-bottom:1px solid var(--border)}
.nav{max-width:1180px;margin:0 auto;padding:14px 22px;display:flex;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:19px;color:var(--text);letter-spacing:-.02em}
.brand .logo-ring{width:28px;height:28px;border-radius:9px;background:linear-gradient(135deg,#0d9488,#0284c7);display:grid;place-items:center;color:#fff;font-size:14px;font-weight:900;box-shadow:0 4px 12px rgba(13,148,136,.3)}
.brand small{font-weight:700;font-size:11px;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.3);padding:3px 9px;border-radius:999px;letter-spacing:.03em;text-transform:uppercase}
.links{display:flex;align-items:center;gap:4px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px;transition:.15s}
.links a:hover{color:var(--text);background:var(--surface2);text-decoration:none}
.links a.active{color:#fff;background:linear-gradient(135deg,#0d9488,#0284c7);box-shadow:0 4px 12px rgba(2,132,199,.22);text-decoration:none}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;padding:11px 20px;border-radius:11px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid transparent;transition:.18s;text-decoration:none}
.btn-primary{background:linear-gradient(135deg,#0d9488,#0284c7);color:#fff;box-shadow:0 6px 18px rgba(13,148,136,.25)}
.btn-primary:hover{transform:translateY(-1px);box-shadow:0 8px 22px rgba(2,132,199,.32);text-decoration:none}
.btn-sec{background:var(--surface);color:var(--text);border-color:var(--border)}
.btn-sec:hover{border-color:var(--cyan);background:var(--surface2);text-decoration:none}
.btn-sm{padding:6px 12px;font-size:13px;border-radius:8px}
.hero-grid{display:grid;grid-template-columns:1.25fr 1fr;gap:36px;align-items:center;padding:48px 0 28px}
@media(max-width:860px){.hero-grid{grid-template-columns:1fr;padding:30px 0 18px}}
.status-pill{display:inline-flex;align-items:center;gap:8px;font-size:13px;font-weight:700;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.35);padding:5px 14px;border-radius:999px;margin-bottom:16px}
.status-pill .pulse{width:9px;height:9px;border-radius:50%;background:#10b981;box-shadow:0 0 10px #10b981;animation:navPulse 1.5s infinite}@keyframes navPulse{0%,100%{transform:scale(1);opacity:1}50%{transform:scale(.75);opacity:.4}}
h1{margin:0 0 14px;font-size:clamp(30px,4.2vw,46px);line-height:1.12;letter-spacing:-.03em;color:var(--text)}
.grad-txt{background:linear-gradient(135deg,#0d9488,#0284c7,#4f46e5);-webkit-background-clip:text;-webkit-text-fill-color:transparent}
.lead{margin:0 0 26px;font-size:17px;color:var(--muted)}
.hero-art{background:linear-gradient(145deg,#0b1f33,#0f3554 55%,#0d5c63);border-radius:22px;padding:24px;color:#e0f2fe;box-shadow:0 20px 50px rgba(11,31,51,.18);position:relative;overflow:hidden}
.hero-art svg{width:100%;height:auto;display:block}
.hero-caption{display:flex;justify-content:space-between;align-items:center;margin-top:12px;font-size:12px;color:#99f6e4;font-weight:600}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:16px;margin:24px 0}
.kpi{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:20px 22px;box-shadow:var(--shadow);transition:border-color .2s,transform .2s}.kpi:hover{border-color:rgba(56,189,248,.45);transform:translateY(-2px)}
.kpi .lbl{font-size:12px;text-transform:uppercase;letter-spacing:.05em;color:var(--muted);font-weight:700;margin-bottom:6px}
.kpi .val{font-size:28px;font-weight:800;letter-spacing:-.02em;color:var(--text)}
.kpi .sub{font-size:13px;color:var(--muted);margin-top:4px}
.grid3{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:18px;margin:24px 0}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(340px,1fr));gap:18px;margin:24px 0}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:24px 26px;margin-bottom:20px;box-shadow:var(--shadow)}
.card h2{margin:0 0 10px;font-size:20px;letter-spacing:-.01em;display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
.card h3{margin:0 0 8px;font-size:17px}
.muted{color:var(--muted)}
.small{font-size:13px}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
.err-banner{display:none;background:rgba(239,68,68,.16);border:1px solid rgba(248,113,113,.45);color:#fca5a5;padding:12px 16px;border-radius:12px;margin:16px 0;font-size:14px;font-weight:600}
.tbl-wrap{overflow-x:auto;margin-top:12px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:700;font-size:12px;text-transform:uppercase;letter-spacing:.04em;padding:11px 12px;border-bottom:2px solid var(--border);background:var(--surface2)}
td{padding:12px;border-bottom:1px solid var(--border);vertical-align:middle}
tr:hover td{background:rgba(56,189,248,.09);transition:background .15s}
tr:last-child td{border-bottom:none}
.pill{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.18);color:#34d399}
.pill-r{background:rgba(239,68,68,.18);color:#fca5a5}
.pill-b{background:rgba(56,189,248,.16);color:#7dd3fc}
.pill-a{background:rgba(245,158,11,.18);color:#fcd34d}
.sdot{width:8px;height:8px;border-radius:50%;display:inline-block}
.sdot-g{background:#16a34a}
.sdot-r{background:#dc2626}
.input-row{display:flex;gap:10px;flex-wrap:wrap;margin-top:10px}
input[type=text],input[type=password],input[type=number],select{flex:1;min-width:220px;background:var(--surface);border:1.5px solid var(--border);color:var(--text);padding:11px 14px;border-radius:10px;font-size:14px}
input:focus,select:focus{outline:none;border-color:var(--teal);box-shadow:0 0 0 3px rgba(13,148,136,.12)}
.cmd-box{background:#0b1f33;color:#e0f2fe;border-radius:12px;padding:16px 18px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;overflow-x:auto;margin:12px 0;white-space:pre-wrap;word-break:break-all}
.tabs{display:flex;gap:8px;margin:10px 0;flex-wrap:wrap}
.tab{background:var(--surface2);border:1.5px solid var(--border);color:var(--muted);padding:8px 16px;border-radius:10px;cursor:pointer;font-weight:700;font-size:13px;transition:.15s}
.tab.active{background:var(--teal);color:#fff;border-color:var(--teal)}
.mode-box{border:2px solid var(--border);border-radius:14px;padding:16px;cursor:pointer;transition:.18s;background:var(--surface2);color:var(--text)}.mode-box:hover{border-color:var(--cyan);background:#182c4d}
.mode-box.active{border-color:var(--teal-dark);background:rgba(20,184,166,.16);box-shadow:0 0 24px rgba(20,184,166,.22)}
.smiles{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:var(--text);background:var(--surface2);border:1px solid var(--border);padding:4px 8px;border-radius:6px;cursor:pointer;display:inline-block;max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;vertical-align:middle}
.smiles:hover{border-color:var(--cyan)}
details{margin-top:14px;background:var(--surface2);border:1px solid var(--border);border-radius:12px;padding:12px 16px}
summary{cursor:pointer;font-weight:700;font-size:14px;color:var(--teal-dark)}
footer{margin-top:44px;padding-top:22px;border-top:1px solid var(--border);color:var(--muted);font-size:13px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:12px}
</style>
</head>
<body>
<header><nav class="nav">
  <a class="brand" href="/"><img src="/logo.svg" alt="CuraHash" width="38" height="38" style="border-radius:10px;box-shadow:0 0 16px rgba(45,212,191,.45)">CuraHash <small>Testnet</small></a>
  <div class="links">
    <a class="active" href="/">Accueil</a>
    <a href="/pool">Pool</a>
    <a href="/blocks">Blocs</a>
    <a href="/explorer">Explorer</a>
    <a href="/science">Science & Labos</a>
    <a href="/wallet">Web Wallet</a>
    <button type="button" id="langBtn" class="btn btn-sec btn-sm" style="margin-left:6px;padding:5px 10px" title="Français / English">EN</button>
  </div>
</nav></header>
<script>
(function(){
  const EN_EXACT={
    "Accueil":"Home","Pool Solo / PPLNS":"Solo / PPLNS Pool","Explorer Crypto":"Crypto Explorer",
    "Science & Labos":"Science & Labs","Web Wallet":"Web Wallet",
    "Commencer à miner":"Start Mining","Explorer les molécules 3D":"Explore 3D Molecules",
    "Ouvrir le Web Wallet":"Open Web Wallet","Voir l'Explorer Crypto":"Open Crypto Explorer",
    "Pool de Minage Intégrée":"Built-in Mining Pool","Configurer mon mineur":"Setup My Miner",
    "Suivre mon adresse de minage":"Track My Mining Address","Afficher mes stats":"Show My Stats",
    "Mineurs connectés en direct":"Live Connected Miners","Blocs récents trouvés par la Pool":"Recent Pool Blocks",
    "Copier la commande":"Copy Command","Copié ✓":"Copied ✓",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer","Rechercher":"Search",
    "Derniers Blocs":"Latest Blocks","Dernières Transactions & Paiements":"Latest Transactions & Payouts",
    "Portail Science & Laboratoires":"Science & Laboratory Portal","Molécules certifiées AutoDock Vina 1.2.7":"AutoDock Vina 1.2.7 Certified Molecules",
    "Télécharger Windows (.exe .zip)":"Download Windows (.exe .zip)","Télécharger Linux (.tar.gz)":"Download Linux (.tar.gz)",
    "Empreinte SHA256":"SHA256 Checksum","Code Open-Source GitHub":"GitHub Open Source",
    "Mode PPLNS (Partagé)":"PPLNS Mode (Shared)","Mode SOLO (100 % pour toi)":"SOLO Mode (100% yours)",
    "Statut":"Status","Mineur":"Miner","Puissance GPU":"GPU Hashrate","Vérifiée Pool":"Pool Verified",
    "Shares (OK / Rejetés)":"Shares (OK / Rejected)","Dernier share":"Last Share",
    "Hauteur":"Height","Hash du bloc":"Block Hash","Récompense":"Reward","Date":"Time",
    "Cible PDB":"PDB Target","Affinité Vina":"Vina Affinity","Molécule & SMILES":"Molecule & SMILES",
    "Filtres Labo":"Lab Filters","Exports":"Exports","Certifiée":"Certified","Nouvelle":"Novel",
    "Puissance Pool":"Pool Hashrate","Mineurs actifs":"Active Miners","Bloc actuel":"Current Block",
    "Difficulté réseau":"Network Difficulty","Récompense / bloc":"Block Reward",
    "Verrouiller":"Lock","Oublier":"Forget","Créer un nouveau wallet":"Create New Wallet"
  };
  const EN_SUB=[
    ["Tu mines avec les autres : chaque bloc trouvé (10 CURA) est partagé équitablement selon tes shares récents. Paiements réguliers.","You mine with the pool: each block found (10 CURA) is shared fairly by recent shares for steady payouts."],
    ["Tu mines pour toi seul : si tu trouves un bloc, tu gardes 100 % des 10 CURA","You mine solo: when you find a block, you keep 100% of the 10 CURA"],
    ["directement sur cette pool avec l'option","directly on this pool with the flag"],
    ["aucun nœud séparé à installer !","no separate node to install!"],
    ["Crée ton adresse :","Create your address:"],
    ["Télécharge le mineur (1 clic) :","Download the miner (1-click):"],
    ["Copie et lance la commande :","Copy and run the command:"],
    ["La blockchain utile qui met la puissance des GPU au service de la découverte de nouveaux antibiotiques.","The useful PoUW blockchain dedicating GPU compute to deterministic antibiotic & molecular discovery."],
    ["Chaque bloc miné évalue des molécules réelles sur de vraies protéines expérimentales (RCSB PDB).","Every mined block screens real drug-like molecules against experimental RCSB PDB proteins."],
    ["Recherche par hauteur de bloc, hash de bloc, hash de transaction ou adresse cura1...","Search by block height, block hash, transaction hash, or cura1... address"],
    ["Portefeuille non-custodial 100 % navigateur (clés privées jamais envoyées au serveur).","100% client-side non-custodial wallet (private keys never leave your browser)."],
    ["API Exchanges prêtes sur le nœud","Exchange-Ready Node APIs"],
    ["Télécharger les données scientifiques (FAIR Open Science)","Download Scientific Data (FAIR Open Science)"],
    ["Aucune molécule certifiée pour l'instant.","No certified molecules yet."],
    ["Aucun mineur connecté.","No miners connected."],
    ["actualisation…","updating…"]
  ];
  let lang=localStorage.getItem("curahash_lang")||"fr";
  function translateNode(root){
    if(lang!=="en") return;
    const w=document.createTreeWalker(root,NodeFilter.SHOW_TEXT,null);
    let n;
    while((n=w.nextNode())){
      const p=n.parentElement;
      if(!p||p.tagName==="SCRIPT"||p.tagName==="STYLE"||p.tagName==="CODE"||p.tagName==="PRE") continue;
      let t=n.nodeValue;
      const tr=t.trim();
      if(!tr) continue;
      if(EN_EXACT[tr]){ n.nodeValue=t.replace(tr,EN_EXACT[tr]); continue; }
      let nt=t;
      for(const [fr,en] of EN_SUB){ if(nt.includes(fr)) nt=nt.replace(fr,en); }
      if(nt!==t) n.nodeValue=nt;
    }
    document.querySelectorAll("input[placeholder]").forEach(el=>{
      if(el.placeholder.includes("Colle ton adresse")) el.placeholder="Paste your cura1... address";
      if(el.placeholder.includes("Rechercher")) el.placeholder="Search block height, hash, txid, or cura1... address";
    });
  }
  function applyLang(){
    const b=document.getElementById("langBtn");
    if(b) b.textContent=lang==="fr"?"EN":"FR";
    translateNode(document.body);
  }
  document.addEventListener("DOMContentLoaded",()=>{
    const b=document.getElementById("langBtn");
    if(b) b.addEventListener("click",()=>{
      lang=lang==="fr"?"en":"fr";
      localStorage.setItem("curahash_lang",lang);
      location.reload();
    });
    applyLang();
    if(lang==="en"){
      const mo=new MutationObserver(muts=>muts.forEach(m=>m.addedNodes.forEach(nd=>{if(nd.nodeType===1)translateNode(nd);})));
      mo.observe(document.body,{childList:true,subtree:true});
    }
  });
})();
</script>
<div class="wrap">
  <div id="errBox" class="err-banner">Nœud temporairement injoignable — nouvelle tentative dans 5 s…</div>

  <section class="hero-grid">
    <div>
      <div class="status-pill"><span class="pulse"></span>Réseau de test ouvert · Jetons de test (tCURA)</div>
      <h1>Transforme la puissance GPU en <span class="grad-txt">futures découvertes médicales</span>.</h1>
      <p class="lead">CuraHash est la première blockchain open-source dont le minage teste de vraies molécules en 3D contre les bactéries résistantes (tuberculose, MRSA, paludisme). Chaque bloc miné rémunère les mineurs et offre des candidats vérifiés aux laboratoires et universités.</p>
      <div style="display:flex;gap:12px;flex-wrap:wrap">
        <a class="btn btn-primary" href="/pool">Commencer à miner</a>
        <a class="btn btn-sec" href="/science">Explorer les molécules 3D</a>
      </div>
    </div>
    <div class="hero-art">
      <svg viewBox="0 0 420 270" fill="none" xmlns="http://www.w3.org/2000/svg" aria-label="Structure moléculaire 3D CuraHash">
        <defs>
          <radialGradient id="g1" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="#2dd4bf"/><stop offset="100%" stop-color="#0d9488"/></radialGradient>
          <radialGradient id="g2" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="#38bdf8"/><stop offset="100%" stop-color="#0284c7"/></radialGradient>
          <radialGradient id="g3" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="#a5b4fc"/><stop offset="100%" stop-color="#4f46e5"/></radialGradient>
        </defs>
        <g stroke="#38bdf8" stroke-opacity="0.35" stroke-width="2">
          <line x1="80" y1="135" x2="155" y2="75"/><line x1="155" y1="75" x2="255" y2="75"/>
          <line x1="255" y1="75" x2="320" y2="135"/><line x1="320" y1="135" x2="255" y2="195"/>
          <line x1="255" y1="195" x2="155" y2="195"/><line x1="155" y1="195" x2="80" y2="135"/>
          <line x1="155" y1="75" x2="205" y2="135"/><line x1="255" y1="195" x2="205" y2="135"/>
          <line x1="320" y1="135" x2="378" y2="102"/><line x1="80" y1="135" x2="34" y2="165"/>
          <line x1="255" y1="75" x2="295" y2="32"/>
        </g>
        <circle cx="205" cy="135" r="78" stroke="#2dd4bf" stroke-opacity="0.2" stroke-dasharray="5 6" stroke-width="1.5"/>
        <circle cx="205" cy="135" r="112" stroke="#38bdf8" stroke-opacity="0.14" stroke-dasharray="3 7" stroke-width="1.5"/>
        <circle cx="80" cy="135" r="13" fill="url(#g2)"/>
        <circle cx="155" cy="75" r="15" fill="url(#g1)"/>
        <circle cx="255" cy="75" r="14" fill="url(#g2)"/>
        <circle cx="320" cy="135" r="16" fill="url(#g3)"/>
        <circle cx="255" cy="195" r="14" fill="url(#g1)"/>
        <circle cx="155" cy="195" r="13" fill="url(#g2)"/>
        <circle cx="205" cy="135" r="19" fill="url(#g1)">
          <animate attributeName="r" values="18;21;18" dur="3s" repeatCount="indefinite"/>
        </circle>
        <circle cx="378" cy="102" r="9" fill="#99f6e4"/>
        <circle cx="34" cy="165" r="8" fill="#7dd3fc"/>
        <circle cx="295" cy="32" r="9" fill="#c7d2fe"/>
        <text x="205" y="140" text-anchor="middle" fill="#042f2e" font-size="11" font-weight="800" font-family="sans-serif">PDB</text>
      </svg>
      <div class="hero-caption">
        <span>Docking 3D déterministe · AutoDock Vina 1.2.7</span>
        <span id="heroBlocks">Bloc #--</span>
      </div>
    </div>
  </section>

  <div class="kpis">
    <div class="kpi"><div class="lbl">Puissance de criblage</div><div class="val" id="kHash">--</div><div class="sub">Molécules testées / seconde</div></div>
    <div class="kpi"><div class="lbl">Récompense par bloc</div><div class="val">10 tCURA</div><div class="sub">1 bloc toutes les ~60 s</div></div>
    <div class="kpi"><div class="lbl">Molécules certifiées 3D</div><div class="val" id="kCert">--</div><div class="sub">Export .SDF + PubChem / ZINC20</div></div>
    <div class="kpi"><div class="lbl">Espace moléculaire</div><div class="val">1,07 milliard</div><div class="sub">Candidats médicinales valides</div></div>
  </div>

  <div class="grid3">
    <div class="card">
      <h3>1. Miner (Solo ou PPLNS)</h3>
      <p class="muted">Un seul mineur NVIDIA, AMD, Intel &amp; CPU. Choisis entre <strong>PPLNS</strong> (revenus réguliers) ou <strong>SOLO</strong> (100 % du bloc). Chaque GPU tourne indépendamment.</p>
      <a class="btn btn-sec" href="/pool">Ouvrir la Pool &rarr;</a>
    </div>
    <div class="card">
      <h3>2. Explorer la Blockchain</h3>
      <p class="muted">Vrai explorateur crypto : suis les blocs, les hash de transactions, les adresses <code>cura1...</code> et les API standard prêtes pour les exchanges.</p>
      <a class="btn btn-sec" href="/explorer">Explorer Crypto &rarr;</a>
    </div>
    <div class="card">
      <h3>3. Recherche &amp; Laboratoires</h3>
      <p class="muted">Télécharge les poses 3D <code>.SDF</code> pour PyMOL/ChimeraX, le bundle FAIR + BibTeX, ou soumets ta propre protéine PDB en <code>CURA</code>.</p>
      <a class="btn btn-sec" href="/science">Portail Science &rarr;</a>
    </div>
  </div>

  <div class="card">
    <h2><span>Preuve scientifique vérifiée</span><span class="pill pill-g">AutoDock Vina 1.2.7 · ROC-AUC 1,000</span></h2>
    <p class="muted">Nos candidats sont re-validés de manière indépendante en 3D sur de vraies protéines cristallographiques (RCSB PDB). <strong>Plus le score en kcal/mol est négatif, plus la liaison avec la bactérie est forte.</strong></p>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Groupe comparé</th><th>Score Vina moyen</th><th>Meilleur score</th><th>Filtres chimiques</th></tr></thead>
        <tbody>
          <tr><td><strong>Candidats découverts par CuraHash (n=15)</strong></td><td><span class="pill pill-g">-7,13 kcal/mol</span></td><td><strong>-8,49 kcal/mol</strong></td><td>14/15 propres</td></tr>
          <tr><td>Antibiotiques cliniques de référence (n=6)</td><td><span class="pill pill-b">-6,11 kcal/mol</span></td><td>-7,64 kcal/mol</td><td>6/6 propres</td></tr>
          <tr><td>Témoins négatifs inactifs (n=6)</td><td><span class="pill pill-a">-2,81 kcal/mol</span></td><td>-3,11 kcal/mol</td><td>6/6 propres</td></tr>
        </tbody>
      </table>
    </div>
    <div style="margin-top:14px;padding:14px 16px;background:rgba(20,184,166,.14);border:1px solid rgba(45,212,191,.38);color:#e2e8f0;border-radius:12px;font-size:14px">
      <strong>Validation ChEMBL (EMBL-EBI) sur MDR-TB (<code>4TZK</code>) :</strong> <strong>8/8 vrais inhibiteurs actifs (IC50 &le; 500 nM)</strong> classés devant <strong>8/8 témoins</strong> — <strong>ROC-AUC = 1,000</strong>.
    </div>
    <details>
      <summary>Détails techniques, Exchanges &amp; Programme Testeurs</summary>
      <p class="small muted" style="margin:10px 0 0">
        • <strong>Architecture égalitaire :</strong> chaque <code>cura-node</code> intègre la Pool Solo/PPLNS, l'Explorer et les API Exchanges (<code>/api/tx/:hash</code>, <code>/api/address/:addr/txs</code>, <code>/api/address/validate/:addr</code>).<br>
        • <strong>Programme Testeurs :</strong> 1 % plafonné (210 000 CURA max, limite 15 %/adresse) réservé au Genesis Mainnet pour les testeurs du Testnet, 99 % Fair Launch.<br>
        • <strong>Rigueur médicale :</strong> le docking sélectionne des candidats prometteurs ; seule l'expérimentation <em>in vitro</em> valide un médicament.
      </p>
    </details>
  </div>

  <footer>
    <span>CuraHash — Open-Source (MIT) · BioTech Proof-of-Useful-Work</span>
    <span><a href="/api/info">API Node</a> · <a href="/science">Portail Science</a> · <a href="/explorer">Explorer Crypto</a></span>
  </footer>
</div>
<script>
function fmtRate(n){if(!n||n<=0)return "0 mol/s";if(n>=1e6)return (n/1e6).toFixed(2)+" M mol/s";if(n>=1e3)return (n/1e3).toFixed(1)+" k mol/s";return Math.round(n)+" mol/s";}
async function load(){
  try{
    const [info, pool, wk, cert] = await Promise.all([
      fetch("/api/info").then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch("/api/pool/stats").then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch("/api/pool/workers").then(r=>r.ok?r.json():{workers:[]}).catch(()=>({workers:[]})),
      fetch("/api/certified").then(r=>r.ok?r.json():{count:0}).catch(()=>({count:0}))
    ]);
    document.getElementById("errBox").style.display="none"; const lt=document.getElementById("liveTxt"); if(lt){lt.textContent="LIVE · "+new Date().toLocaleTimeString(); const lb=document.getElementById("liveBadge"); if(lb){lb.classList.add("flash-upd"); setTimeout(()=>lb.classList.remove("flash-upd"),450);}}
    const now=Date.now()/1000;
    const repSum=(wk.workers||[]).filter(w=>(now-(w.last_seen||0))<180).reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    document.getElementById("kHash").textContent=fmtRate(repSum||pool.est_pool_hashrate_lps||0);
    document.getElementById("kCert").textContent=(cert.lab_certified??cert.count??0)+" / "+(cert.count??0);
    document.getElementById("heroBlocks").textContent="Bloc #"+(info.height??0);
  }catch(e){
    document.getElementById("errBox").style.display="block";
  }
}
load(); setInterval(load, 5000);
</script>
<script src="/i18n.js"></script></body></html>"##;

const POOL_HTML: &str = r##"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>CuraHash Pool — PPLNS &amp; SOLO Mining Dashboard</title>
<style>
:root{
  --bg:#060d18; --surface:#0c1729; --surface2:#13233d; --border:#1e3557;
  --text:#f1f5f9; --muted:#94a3b8; --teal:#14b8a6; --teal-dark:#2dd4bf;
  --cyan:#38bdf8; --indigo:#818cf8; --amber:#f59e0b; --red:#f87171;
  --shadow:0 12px 36px rgba(0,0,0,.45); --radius:16px;
}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.6;background:radial-gradient(1100px 450px at 85% -10%,rgba(56,189,248,.12),transparent 60%),radial-gradient(900px 420px at 10% 0%,rgba(20,184,166,.10),transparent 55%),var(--bg);color:var(--text)}
a{color:var(--cyan);text-decoration:none} a:hover{text-decoration:underline}
.wrap{max-width:1200px;margin:0 auto;padding:0 22px 72px}
header{position:sticky;top:0;z-index:30;background:rgba(6,13,24,.90);backdrop-filter:blur(16px);border-bottom:1px solid var(--border)}
.nav{max-width:1200px;margin:0 auto;padding:14px 22px;display:flex;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:19px;color:var(--text);letter-spacing:-.02em}
.brand small{font-weight:700;font-size:11px;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.35);padding:3px 9px;border-radius:999px;text-transform:uppercase}
.links{display:flex;align-items:center;gap:4px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px;transition:.15s}
.links a:hover{color:var(--text);background:var(--surface2);text-decoration:none}
.links a.active{color:#fff;background:linear-gradient(135deg,#0d9488,#0284c7);box-shadow:0 4px 12px rgba(2,132,199,.28);text-decoration:none}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;padding:10px 18px;border-radius:11px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid transparent;transition:.18s;text-decoration:none}
.btn-primary{background:linear-gradient(135deg,#0d9488,#0284c7);color:#fff;box-shadow:0 6px 18px rgba(13,148,136,.28)}
.btn-primary:hover{filter:brightness(1.1);transform:translateY(-1px);text-decoration:none}
.btn-sec{background:var(--surface2);color:var(--text);border:1px solid var(--border)}
.btn-sec:hover{border-color:var(--cyan);background:#192e4f;text-decoration:none}
.btn-sm{padding:6px 12px;font-size:13px;border-radius:8px}
.pool-head{display:flex;align-items:center;justify-content:space-between;gap:16px;flex-wrap:wrap;padding:28px 0 12px}
h1{margin:0;font-size:clamp(26px,3.4vw,38px);letter-spacing:-.02em}
.live-pill{display:inline-flex;align-items:center;gap:8px;padding:7px 14px;border-radius:999px;background:rgba(16,185,129,.15);border:1px solid rgba(52,211,153,.4);color:#34d399;font-size:13px;font-weight:700}
.live-dot{width:9px;height:9px;border-radius:50%;background:#10b981;box-shadow:0 0 10px #10b981;animation:livePulse 1.5s infinite}
@keyframes livePulse{0%,100%{opacity:1;transform:scale(1)}50%{opacity:.35;transform:scale(.8)}}
.flash-upd{box-shadow:0 0 0 2px rgba(45,212,191,.75)!important}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:14px;margin:16px 0 20px}
.kpi{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:18px 20px;box-shadow:var(--shadow);transition:border-color .2s,transform .2s}
.kpi:hover{border-color:rgba(56,189,248,.45);transform:translateY(-2px)}
.kpi .lbl{font-size:11.5px;text-transform:uppercase;letter-spacing:.05em;color:var(--muted);font-weight:700;margin-bottom:6px}
.kpi .val{font-size:26px;font-weight:800;letter-spacing:-.02em;color:var(--text)}
.kpi .sub{font-size:12.5px;color:var(--muted);margin-top:4px}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:22px 24px;margin-bottom:18px;box-shadow:var(--shadow)}
.card h2{margin:0 0 12px;font-size:19px;display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(320px,1fr));gap:16px}
.muted{color:var(--muted)} .small{font-size:13px} .mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
.input-row{display:flex;gap:10px;flex-wrap:wrap;margin-top:8px}
input[type=text]{flex:1;min-width:240px;background:#081120;border:1.5px solid var(--border);color:var(--text);padding:11px 14px;border-radius:10px;font-size:14px}
input[type=text]:focus{outline:none;border-color:var(--teal-dark);box-shadow:0 0 0 3px rgba(45,212,191,.16)}
.tbl-wrap{overflow-x:auto;margin-top:10px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:700;font-size:12px;text-transform:uppercase;letter-spacing:.04em;padding:11px 12px;border-bottom:2px solid var(--border);background:var(--surface2)}
td{padding:11px 12px;border-bottom:1px solid var(--border);vertical-align:middle}
tr:hover td{background:rgba(56,189,248,.09)}
tr:last-child td{border-bottom:none}
.pill{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.18);color:#34d399}
.pill-r{background:rgba(239,68,68,.18);color:#fca5a5}
.pill-b{background:rgba(56,189,248,.16);color:#7dd3fc}
.pill-a{background:rgba(245,158,11,.18);color:#fcd34d}
.sdot{width:8px;height:8px;border-radius:50%;display:inline-block}
.sdot-g{background:#10b981;box-shadow:0 0 6px #10b981} .sdot-r{background:#ef4444}
.chart-wrap{background:#081120;border:1px solid var(--border);border-radius:12px;padding:14px 16px;margin-top:10px}
.mode-box{border:2px solid var(--border);border-radius:14px;padding:16px;cursor:pointer;transition:.18s;background:var(--surface2);color:var(--text)}
.mode-box:hover{border-color:var(--cyan);background:#182c4d}
.mode-box.active{border-color:var(--teal-dark);background:rgba(20,184,166,.16);box-shadow:0 0 22px rgba(20,184,166,.22)}
.cmd-box{background:#050b14;border:1px solid var(--border);color:#7dd3fc;border-radius:12px;padding:14px 16px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;overflow-x:auto;margin:12px 0;white-space:pre-wrap;word-break:break-all}
.tabs{display:flex;gap:8px;margin:10px 0;flex-wrap:wrap}
.tab{background:var(--surface2);border:1.5px solid var(--border);color:var(--muted);padding:7px 15px;border-radius:10px;cursor:pointer;font-weight:700;font-size:13px}
.tab.active{background:var(--teal);color:#fff;border-color:var(--teal)}
.err-banner{display:none;background:rgba(239,68,68,.16);border:1px solid rgba(248,113,113,.45);color:#fca5a5;padding:12px 16px;border-radius:12px;margin:14px 0;font-size:14px;font-weight:600}
footer{margin-top:40px;padding-top:20px;border-top:1px solid var(--border);color:var(--muted);font-size:13px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:12px}
</style>
</head>
<body>
<header><nav class="nav">
  <a class="brand" href="/"><img src="/logo.svg" alt="CuraHash" width="38" height="38" style="border-radius:10px;box-shadow:0 0 16px rgba(45,212,191,.45)">CuraHash <small>Pool</small></a>
  <div class="links">
    <a href="/">Accueil</a>
    <a class="active" href="/pool">Pool</a>
    <a href="/blocks">Blocs</a>
    <a href="/explorer">Explorer</a>
    <a href="/science">Science &amp; Labos</a>
    <a href="/wallet">Web Wallet</a>
    <button type="button" id="langBtn" class="btn btn-sec btn-sm" style="margin-left:6px;padding:5px 10px">EN</button>
  </div>
</nav></header>
<div class="wrap">
  <div id="errBox" class="err-banner">Nœud temporairement injoignable — nouvelle tentative dans 5 s…</div>

  <div class="pool-head">
    <div>
      <h1>Pool de Minage CuraHash <span class="pill pill-b" style="vertical-align:middle;font-size:13px">Hybride PPLNS + SOLO</span></h1>
      <div class="muted small" style="margin-top:4px">Noyau scientifique <strong>MolHash-V2 (1,07 milliard de molécules × 10 protéines PDB OMS)</strong> · Paiements directs on-chain (0 seuil) · Frais 2 % (Pot de Listing)</div>
    </div>
    <div style="display:flex;gap:10px;align-items:center;flex-wrap:wrap">
      <a class="btn btn-sec btn-sm" href="/blocks">Voir tous les blocs →</a>
      <div id="liveBadge" class="live-pill"><span class="live-dot"></span><span id="liveTxt">LIVE · actualisation…</span></div>
    </div>
  </div>

  <!-- TOP POOL KPIs -->
  <section class="kpis">
    <div class="kpi"><div class="lbl">Hashrate Pool (Temps Réel)</div><div class="val" id="pHash" style="color:#2dd4bf">—</div><div class="sub">Molécules 3D testées / sec</div></div>
    <div class="kpi"><div class="lbl">Mineurs / Workers Actifs</div><div class="val" id="pWorkers">—</div><div class="sub" id="pAddrCnt">Adresses uniques</div></div>
    <div class="kpi"><div class="lbl">Difficulté Réseau</div><div class="val" id="pDiff">—</div><div class="sub" id="pShareDiff">VarDiff auto</div></div>
    <div class="kpi"><div class="lbl">Blocs Trouvés / Hauteur</div><div class="val" id="pBlocks">—</div><div class="sub" id="pReward">10 tCURA / bloc</div></div>
    <div class="kpi"><div class="lbl">Validité Shares Pool</div><div class="val" id="pValid" style="color:#34d399">—</div><div class="sub" id="pSharesSub">Fenêtre PPLNS 500</div></div>
    <div class="kpi" style="border-color:rgba(129,140,248,.45)"><div class="lbl">Réseau Global Blockchain</div><div class="val" id="pNetNodes" style="color:#a5b4fc">—</div><div class="sub" id="pNetSub">Nœuds · Mineurs globaux</div></div>
    <div class="kpi" style="border-color:rgba(56,189,248,.38)"><div class="lbl">Blocs PPLNS</div><div class="val" id="blkPplnsCnt" style="color:#38bdf8">—</div><div class="sub" id="blkPplnsLast">Dernier : —</div></div>
    <div class="kpi" style="border-color:rgba(251,191,36,.38)"><div class="lbl">Blocs SOLO</div><div class="val" id="blkSoloCnt" style="color:#fbbf24">—</div><div class="sub" id="blkSoloLast">Dernier : —</div></div>
  </section>

  <!-- MINER ADDRESS SEARCH BAR (opens dedicated /miner page) -->
  <section class="card" style="border-color:rgba(45,212,191,.45);padding:16px 20px">
    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;margin-bottom:10px">
      <h2 style="margin:0;font-size:17px">Mon Tableau de Bord Mineur <span class="pill pill-g">Page dédiée</span></h2>
      <span class="muted small">Entre ton adresse <span class="mono">cura1...</span> pour ouvrir ta page de statistiques</span>
    </div>
    <div class="input-row">
      <input type="text" id="addrLookup" placeholder="Colle ton adresse cura1... pour ouvrir ton tableau de bord personnel" onkeydown="if(event.key==='Enter')openMinerPage()">
      <button class="btn btn-primary" type="button" onclick="openMinerPage()">Ouvrir mes stats →</button>
    </div>
  </section>

  <!-- EXCHANGE LISTING TREASURY (OPTION A) -->
  <section class="card" style="border-color:rgba(251,191,36,.32);background:linear-gradient(135deg,rgba(251,191,36,.07),rgba(13,22,38,.95))">
    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px">
      <div>
        <div style="font-size:12px;font-weight:700;letter-spacing:.06em;text-transform:uppercase;color:#fbbf24">Pot de Listing Exchange · 100 % Transparent On-Chain</div>
        <div style="font-size:14px;margin-top:4px"><strong>0 % Premine (Fair-Launch)</strong> — <span id="trFee">2.0</span> % de frais de la pool officielle sont reversés directement au financement du listing exchange : <code id="trAddr" class="mono">—</code></div>
      </div>
      <div style="text-align:right">
        <div style="font-size:22px;font-weight:800;color:#fbbf24" id="trBal">—</div>
        <div class="muted small" id="trGoal">Objectif : 50 000 CURA</div>
      </div>
    </div>
    <div style="margin-top:10px;height:8px;border-radius:999px;background:#07101f;overflow:hidden;border:1px solid rgba(251,191,36,.22)">
      <div id="treasuryBar" style="height:100%;width:1.5%;background:linear-gradient(90deg,#f59e0b,#2dd4bf);transition:width .4s"></div>
    </div>
  </section>

  <!-- TESTNET END / MAINNET LAUNCH BANNER -->
  <section class="card" style="border-color:rgba(52,211,153,.38);background:linear-gradient(135deg,rgba(16,185,129,.09),rgba(13,22,40,.96))">
    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px">
      <div>
        <div style="font-size:12px;font-weight:700;text-transform:uppercase;letter-spacing:.08em;color:#34d399">Fin du Testnet &amp; Passage Mainnet</div>
        <div style="font-size:15px;font-weight:700;color:#fff;margin-top:3px">Objectif : 20 000 blocs · ou 27 janvier 2027 (1 mois)</div>
        <div class="muted small" style="margin-top:2px">1 % du Mainnet (210 000 CURA) redistribué au prorata des tCURA au snapshot final (annoncé 72 h à l'avance).</div>
      </div>
      <div style="text-align:right;min-width:210px">
        <div class="mono" style="font-size:20px;font-weight:800;color:#34d399" id="tnProgVal">— / 20 000 blocs</div>
        <div class="muted small" id="tnProgSub">Compte à rebours : —</div>
      </div>
    </div>
    <div style="margin-top:10px;height:7px;border-radius:999px;background:#070d19;border:1px solid rgba(52,211,153,.28);overflow:hidden">
      <div id="tnProgBar" style="height:100%;width:1%;background:linear-gradient(90deg,#10b981,#34d399);transition:width .4s"></div>
    </div>
  </section>

  <!-- LIVE HASHRATE CHART -->
  <section class="card">
    <h2>Hashrate Pool en Direct <span class="muted small" id="chartRange">Historique live (actualisation 5 s)</span></h2>
    <div class="chart-wrap">
      <svg id="hashChart" viewBox="0 0 900 180" style="width:100%;height:180px;display:block">
        <defs>
          <linearGradient id="areaG" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#2dd4bf" stop-opacity="0.42"/>
            <stop offset="100%" stop-color="#2dd4bf" stop-opacity="0.0"/>
          </linearGradient>
        </defs>
        <line x1="0" y1="45" x2="900" y2="45" stroke="#1e3557" stroke-dasharray="4 6"/>
        <line x1="0" y1="90" x2="900" y2="90" stroke="#1e3557" stroke-dasharray="4 6"/>
        <line x1="0" y1="135" x2="900" y2="135" stroke="#1e3557" stroke-dasharray="4 6"/>
        <path id="chartArea" fill="url(#areaG)" d=""/>
        <path id="chartLine" fill="none" stroke="#2dd4bf" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" d=""/>
        <text id="chartMaxLbl" x="8" y="16" fill="#94a3b8" font-size="11" font-family="monospace">—</text>
      </svg>
    </div>
  </section>

  <!-- CONNECTED WORKERS -->
  <section class="card">
    <h2>Workers Connectés sur la Pool <span class="pill pill-b" id="wkBadge">0 actifs</span></h2>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Statut</th><th>Worker</th><th>Adresse Wallet</th><th>Hashrate</th><th>Diff Share</th><th>Shares (OK / Rejets)</th><th>Meilleure Affinité</th></tr></thead>
        <tbody id="wkBody"><tr><td colspan="7" class="muted">Chargement des mineurs…</td></tr></tbody>
      </table>
    </div>
  </section>

  <!-- HYBRID PPLNS / SOLO QUICK START -->
  <section class="card">
    <h2>Connecter un Mineur (PPLNS ou SOLO sur la même Pool)</h2>
    <div class="grid2" style="margin-bottom:14px">
      <div class="mode-box active" id="modePplns" onclick="setMode('pplns')">
        <div style="display:flex;justify-content:space-between;align-items:center"><strong>Mode PPLNS (Partagé)</strong><span class="pill pill-g">Recommandé</span></div>
        <div class="muted small" style="margin-top:6px">Paiements réguliers proportionnels à tes shares à chaque bloc trouvé par la pool.</div>
      </div>
      <div class="mode-box" id="modeSolo" onclick="setMode('solo')">
        <div style="display:flex;justify-content:space-between;align-items:center"><strong>Mode SOLO (100 % du bloc)</strong><span class="pill pill-b">--solo</span></div>
        <div class="muted small" style="margin-top:6px">Même URL de pool — ajoute simplement <code>--solo</code> pour garder 100 % des blocs que tu trouves.</div>
      </div>
    </div>
    <div class="input-row">
      <input type="text" id="cfgAddr" placeholder="Ton adresse cura1... (crée-la sur /wallet)" oninput="updateCmd()">
      <input type="text" id="cfgWorker" value="mon_rig_gpu" style="max-width:220px" oninput="updateCmd()">
    </div>
    <div class="tabs">
      <button type="button" class="tab active" id="tabWin" onclick="setOs('win')">Windows (.exe)</button>
      <button type="button" class="tab" id="tabLin" onclick="setOs('lin')">Linux / HiveOS</button>
    </div>
    <div class="cmd-box" id="minerCmd"></div>
    <div style="display:flex;gap:10px;flex-wrap:wrap">
      <button type="button" class="btn btn-primary btn-sm" id="copyBtn" onclick="copyCmd()">Copier la commande</button>
      <a class="btn btn-sec btn-sm" href="https://github.com/Curahash/curahash/releases/tag/v1.0.0-testnet" target="_blank">Télécharger Windows .exe / Linux (v1.0.0-testnet)</a>
      <a class="btn btn-sec btn-sm" href="/wallet">Créer une adresse cura1…</a>
    </div>
  </section>

  <footer>
    <span>CuraHash Built-in Hybrid Pool (PPLNS + SOLO) · MolHash-V2</span>
    <span><a href="/blocks">Blocs</a> · <a href="/explorer">Explorer</a> · <a href="/science">Science</a> · <a href="/wallet">Wallet</a></span>
  </footer>
</div>
<script>
let curMode='pplns', curOs='win', hashHist=[], lastWorkers=[], lastInfo=null;
function fmtH(v){v=Number(v||0);if(v>=1e9)return(v/1e9).toFixed(2)+' G mol/s';if(v>=1e6)return(v/1e6).toFixed(2)+' M mol/s';if(v>=1e3)return(v/1e3).toFixed(1)+' k mol/s';return v.toFixed(0)+' mol/s';}
function escH(s){return String(s??"").replace(/[&<>"'\\]/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;","\"":"&quot;","'":"&#39;","\\":"&#92;"}[c]));}
function shortA(a){return a&&a.length>18?a.slice(0,11)+'…'+a.slice(-7):a||'—';}
function setMode(m){curMode=m;document.getElementById('modePplns').classList.toggle('active',m==='pplns');document.getElementById('modeSolo').classList.toggle('active',m==='solo');updateCmd();}
function setOs(o){curOs=o;document.getElementById('tabWin').classList.toggle('active',o==='win');document.getElementById('tabLin').classList.toggle('active',o==='lin');updateCmd();}
function updateCmd(){
  const a=(document.getElementById('cfgAddr').value.trim()||'TON_ADRESSE_CURA1');
  const w=(document.getElementById('cfgWorker').value.trim()||'rig1');
  const s=curMode==='solo'?' --solo':'';
  const bin=curOs==='win'?'cura-miner.exe':'./cura-miner';
  document.getElementById('minerCmd').textContent=`${bin} --node ${location.origin} --address ${a} --worker ${w} --devices all${s}`;
}
function copyCmd(){navigator.clipboard.writeText(document.getElementById('minerCmd').textContent);const b=document.getElementById('copyBtn');b.textContent='Copié ✓';setTimeout(()=>b.textContent='Copier la commande',1600);}
function drawChart(){
  if(hashHist.length<2)return;
  const max=Math.max(...hashHist,1)*1.15;
  document.getElementById('chartMaxLbl').textContent='Pic: '+fmtH(Math.max(...hashHist));
  const pts=hashHist.map((v,i)=>[Math.round(i*900/(hashHist.length-1)), Math.round(170 - (v/max)*152)]);
  const line='M '+pts.map(p=>p[0]+' '+p[1]).join(' L ');
  document.getElementById('chartLine').setAttribute('d', line);
  document.getElementById('chartArea').setAttribute('d', line+' L 900 180 L 0 180 Z');
}
function openMinerPage(addr){
  const a=(addr||document.getElementById('addrLookup').value||'').trim();
  if(!a) return;
  localStorage.setItem('curahash_my_addr', a);
  window.location.href='/miner?addr='+encodeURIComponent(a);
}
async function refreshPool(){
  try{
    const [info, wks, tr, blksRes]=await Promise.all([fetch('/api/info').then(r=>r.json()), fetch('/api/pool/workers').then(r=>r.json()), fetch('/api/treasury').then(r=>r.json()).catch(()=>null), fetch('/api/blocks?limit=200').then(r=>r.json()).catch(()=>({blocks:[]}))]);
    const bList=(blksRes&&blksRes.blocks)||[];
    const totP=(blksRes&&typeof blksRes.total_pplns==='number')?blksRes.total_pplns:bList.filter(b=>(b.payouts||0)>1).length;
    const totS=(blksRes&&typeof blksRes.total_solo==='number')?blksRes.total_solo:bList.filter(b=>(b.payouts||0)<=1).length;
    const lp=(blksRes&&blksRes.last_pplns)||null;
    const ls=(blksRes&&blksRes.last_solo)||null;
    if(document.getElementById('blkPplnsCnt')){
      document.getElementById('blkPplnsCnt').textContent=String(totP);
      document.getElementById('blkSoloCnt').textContent=String(totS);
      document.getElementById('blkPplnsLast').textContent=lp?('Dernier : #'+lp.height+' · '+lp.target_id):'Aucun bloc';
      document.getElementById('blkSoloLast').textContent=ls?('Dernier : #'+ls.height+' · '+ls.target_id):'Aucun bloc SOLO';
    }
    if(document.getElementById('tnProgVal')){
      const h=Number(info.height||0), goal=20000, pct=Math.min(100, h*100/goal);
      document.getElementById('tnProgVal').textContent=h.toLocaleString()+' / 20 000 blocs ('+pct.toFixed(2)+' %)';
      const endMs=Date.UTC(2027,0,27,20,0,0), rem=Math.max(0, endMs-Date.now());
      const d=Math.floor(rem/86400000), hr=Math.floor((rem%86400000)/3600000);
      document.getElementById('tnProgSub').textContent='Échéance max : 27 janv. 2027 (J-'+d+' · '+hr+' h)';
      document.getElementById('tnProgBar').style.width=Math.max(1.5, pct)+'%';
    }
    if(tr && document.getElementById('trBal')){
      document.getElementById('trFee').textContent=Number(tr.fee_pct||2).toFixed(1);
      document.getElementById('trAddr').textContent=tr.address||'—';
      document.getElementById('trBal').textContent=Number(tr.balance_cura||0).toFixed(4)+' '+(tr.unit||'CURA');
      document.getElementById('trGoal').textContent='Objectif : '+Number(tr.goal_cura||50000).toLocaleString()+' '+(tr.unit||'CURA')+' ('+Number(tr.progress_pct||0).toFixed(2)+' %)';
      document.getElementById('treasuryBar').style.width=Math.max(1.5, Number(tr.progress_pct||0))+'%';
    }
    document.getElementById('errBox').style.display='none';
    const lt=document.getElementById('liveTxt');
    if(lt){lt.textContent='LIVE · '+new Date().toLocaleTimeString();const lb=document.getElementById('liveBadge');lb.classList.add('flash-upd');setTimeout(()=>lb.classList.remove('flash-upd'),450);}
    lastInfo=info; const nowSec=Date.now()/1000; lastWorkers=(wks.workers||[]).filter(w=>(nowSec-(w.last_seen||0))<180);
    const totH=lastWorkers.reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    hashHist.push(totH); if(hashHist.length>40)hashHist.shift(); drawChart();
    const uniq=new Set(lastWorkers.map(w=>w.address)).size;
    const totOk=lastWorkers.reduce((s,w)=>s+(w.shares_accepted||0),0);
    const totRej=lastWorkers.reduce((s,w)=>s+(w.shares_rejected||0),0);
    const vpct=(totOk+totRej)>0?(totOk*100/(totOk+totRej)):100;
    document.getElementById('pHash').textContent=fmtH(totH);
    document.getElementById('pWorkers').textContent=lastWorkers.length;
    document.getElementById('pAddrCnt').textContent=uniq+' adresse(s) unique(s)';
    document.getElementById('pDiff').textContent=info.difficulty;
    document.getElementById('pShareDiff').textContent='Share VarDiff min '+info.pool.share_difficulty;
    document.getElementById('pBlocks').textContent=info.pool.blocks_found+' / #'+info.height;
    document.getElementById('pValid').textContent=vpct.toFixed(1)+' %';
    document.getElementById('pSharesSub').textContent=totOk+' valides · '+totRej+' rejets';
    const net=info.network||{total_nodes:1,total_workers:lastWorkers.length,total_miners:uniq,total_hashrate_lps:totH}; document.getElementById('pNetNodes').textContent=net.total_nodes+' nœud(s)'; document.getElementById('pNetSub').textContent=net.total_workers+' workers · '+fmtH(net.total_hashrate_lps);
    document.getElementById('wkBadge').textContent=lastWorkers.length+' actif(s)';
    document.getElementById('wkBody').innerHTML=lastWorkers.length?lastWorkers.map(w=>{
      const ok=w.shares_accepted||0, rj=w.shares_rejected||0;
      return `<tr><td><span class="sdot sdot-g"></span></td><td class="mono"><strong>${escH(w.worker)}</strong> <span class="pill ${(w.mode==='solo')?'pill-a':'pill-b'}">${(w.mode||'pplns').toUpperCase()}</span></td><td class="mono"><a href="/miner?addr=${encodeURIComponent(w.address)}">${escH(shortA(w.address))}</a></td><td><strong>${fmtH(w.reported_hashrate_lps)}</strong></td><td class="mono">${(w.mode==='solo')?'Réseau (SOLO)':w.current_share_diff}</td><td>${(w.mode==='solo')?'<span class="pill pill-a">Direct Bloc</span>':('<span class="pill pill-g">'+ok+'</span> <span class="pill '+(rj?'pill-r':'pill-b')+'">'+rj+'</span>')}</td><td class="mono" style="color:#2dd4bf">${((w.best_affinity_mkcal||0)/1000).toFixed(3)} kcal/mol</td></tr>`;
    }).join(''):'<tr><td colspan="7" class="muted">Aucun worker connecté.</td></tr>';
  }catch(e){
    document.getElementById('errBox').style.display='block';
  }
}
updateCmd();
const savedA=new URLSearchParams(location.search).get('addr')||localStorage.getItem('curahash_my_addr')||'';
if(savedA){document.getElementById('addrLookup').value=savedA;document.getElementById('cfgAddr').value=savedA;updateCmd();}
refreshPool(); setInterval(refreshPool,5000);
</script>
<script src="/i18n.js"></script></body></html>"##;

const BLOCKS_HTML: &str = r##"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>CuraHash — Blocs Minés (Pool &amp; Réseau)</title>
<style>
:root{--bg:#060d18;--surface:#0c1729;--surface2:#13233d;--border:#1e3557;--text:#f1f5f9;--muted:#94a3b8;--teal:#14b8a6;--cyan:#38bdf8;--radius:16px}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.6;background:var(--bg);color:var(--text)}
a{color:var(--cyan);text-decoration:none} a:hover{text-decoration:underline}
.wrap{max-width:1200px;margin:0 auto;padding:0 22px 72px}
header{position:sticky;top:0;z-index:30;background:rgba(6,13,24,.90);backdrop-filter:blur(16px);border-bottom:1px solid var(--border)}
.nav{max-width:1200px;margin:0 auto;padding:14px 22px;display:flex;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:19px;color:var(--text)}
.brand small{font-weight:700;font-size:11px;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.35);padding:3px 9px;border-radius:999px;text-transform:uppercase}
.links{display:flex;align-items:center;gap:4px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px}
.links a:hover{color:var(--text);background:var(--surface2);text-decoration:none}
.links a.active{color:#fff;background:linear-gradient(135deg,#0d9488,#0284c7);text-decoration:none}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:22px 24px;margin-top:24px}
.tbl-wrap{overflow-x:auto;margin-top:12px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:700;font-size:12px;text-transform:uppercase;padding:11px 12px;border-bottom:2px solid var(--border);background:var(--surface2)}
td{padding:11px 12px;border-bottom:1px solid var(--border)}
tr:hover td{background:rgba(56,189,248,.09)}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
.pill{display:inline-flex;padding:3px 9px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.18);color:#34d399}
.pill-b{background:rgba(56,189,248,.16);color:#7dd3fc}
</style>
</head>
<body>
<header><nav class="nav">
  <a class="brand" href="/"><img src="/logo.svg" alt="CuraHash" width="38" height="38" style="border-radius:10px;box-shadow:0 0 16px rgba(45,212,191,.45)">CuraHash <small>Blocs</small></a>
  <div class="links">
    <a href="/">Accueil</a>
    <a href="/pool">Pool</a>
    <a class="active" href="/blocks">Blocs</a>
    <a href="/explorer">Explorer</a>
    <a href="/science">Science &amp; Labos</a>
    <a href="/wallet">Web Wallet</a>
  </div>
</nav></header>
<div class="wrap">
  <div class="card">
    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px">
      <h1 style="margin:0;font-size:26px">Blocs Minés (MolHash-V2)</h1>
      <span class="pill pill-g" id="blkCount">Chargement…</span>
    </div>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Hauteur</th><th>Il y a</th><th>Cible PDB</th><th>Affinité</th><th>Difficulté</th><th>Récompense</th><th>Paiements</th><th>Mineur</th><th>Hash</th></tr></thead>
        <tbody id="blkBody"><tr><td colspan="9" style="color:var(--muted)">Chargement des blocs…</td></tr></tbody>
      </table>
    </div>
  </div>
</div>
<script>
function ago(ts){const d=Math.max(0,Math.floor(Date.now()/1000-ts));if(d<60)return d+' s';if(d<3600)return Math.floor(d/60)+' min';return Math.floor(d/3600)+' h';}
async function loadBlocks(){
  try{
    const d=await fetch('/api/blocks?limit=50').then(r=>r.json());
    const blks=(d.blocks||[]).filter(b=>b.height>0);
    document.getElementById('blkCount').textContent=blks.length+' derniers blocs (hauteur #'+(blks[0]?.height||0)+')';
    document.getElementById('blkBody').innerHTML=blks.map(b=>`<tr>
      <td class="mono"><strong>#${b.height}</strong></td>
      <td>${ago(b.timestamp)}</td>
      <td><span class="pill pill-b">${b.target_id}</span></td>
      <td class="mono" style="color:#2dd4bf">${Number(b.affinity_kcal||0).toFixed(3)} kcal/mol</td>
      <td class="mono">${b.difficulty}</td>
      <td class="mono" style="color:#34d399">${Number(b.reward_cura||10).toFixed(2)} tCURA</td>
      <td><span class="pill pill-g">${b.payouts||1}</span></td>
      <td class="mono">${b.miner?b.miner.slice(0,11)+'…'+b.miner.slice(-6):'—'}</td>
      <td class="mono"><a href="/explorer?q=${b.hash}">${b.hash.slice(0,14)}…</a></td>
    </tr>`).join('');
  }catch(e){}
}
loadBlocks(); setInterval(loadBlocks, 5000);
</script>
<script src="/i18n.js"></script></body></html>"##;

const EXPLORER_HTML: &str = r##"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Explorer Blockchain — CuraHash (CURA)</title>
<style>
:root{
  --bg:#060d18; --surface:#0c1729; --surface2:#13233d; --border:#1e3557;
  --text:#f1f5f9; --muted:#94a3b8; --teal:#14b8a6; --teal-dark:#2dd4bf;
  --cyan:#38bdf8; --indigo:#818cf8; --amber:#f59e0b; --red:#f87171;
  --shadow:0 12px 36px rgba(0,0,0,.45); --radius:16px;
}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.6;background:radial-gradient(1200px 500px at 85% -10%,rgba(2,132,199,.12),transparent 60%),radial-gradient(900px 450px at 10% 0%,rgba(13,148,136,.10),transparent 55%),var(--bg);color:var(--text)}
a{color:var(--cyan);text-decoration:none}
a:hover{text-decoration:underline}
.wrap{max-width:1180px;margin:0 auto;padding:0 22px 72px}
header{position:sticky;top:0;z-index:30;background:rgba(6,13,24,.88);backdrop-filter:blur(16px);border-bottom:1px solid var(--border)}
.nav{max-width:1180px;margin:0 auto;padding:14px 22px;display:flex;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:19px;color:var(--text);letter-spacing:-.02em}
.brand .logo-ring{width:28px;height:28px;border-radius:9px;background:linear-gradient(135deg,#0d9488,#0284c7);display:grid;place-items:center;color:#fff;font-size:14px;font-weight:900;box-shadow:0 4px 12px rgba(13,148,136,.3)}
.brand small{font-weight:700;font-size:11px;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.3);padding:3px 9px;border-radius:999px;letter-spacing:.03em;text-transform:uppercase}
.links{display:flex;align-items:center;gap:4px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px;transition:.15s}
.links a:hover{color:var(--text);background:var(--surface2);text-decoration:none}
.links a.active{color:#fff;background:linear-gradient(135deg,#0d9488,#0284c7);box-shadow:0 4px 12px rgba(2,132,199,.22);text-decoration:none}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;padding:11px 20px;border-radius:11px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid transparent;transition:.18s;text-decoration:none}
.btn-primary{background:linear-gradient(135deg,#0d9488,#0284c7);color:#fff;box-shadow:0 6px 18px rgba(13,148,136,.25)}
.btn-primary:hover{transform:translateY(-1px);box-shadow:0 8px 22px rgba(2,132,199,.32);text-decoration:none}
.btn-sec{background:var(--surface);color:var(--text);border-color:var(--border)}
.btn-sec:hover{border-color:var(--cyan);background:var(--surface2);text-decoration:none}
.btn-sm{padding:6px 12px;font-size:13px;border-radius:8px}
.hero-grid{display:grid;grid-template-columns:1.25fr 1fr;gap:36px;align-items:center;padding:48px 0 28px}
@media(max-width:860px){.hero-grid{grid-template-columns:1fr;padding:30px 0 18px}}
.status-pill{display:inline-flex;align-items:center;gap:8px;font-size:13px;font-weight:700;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.35);padding:5px 14px;border-radius:999px;margin-bottom:16px}
.status-pill .pulse{width:9px;height:9px;border-radius:50%;background:#10b981;box-shadow:0 0 10px #10b981;animation:navPulse 1.5s infinite}@keyframes navPulse{0%,100%{transform:scale(1);opacity:1}50%{transform:scale(.75);opacity:.4}}
h1{margin:0 0 14px;font-size:clamp(30px,4.2vw,46px);line-height:1.12;letter-spacing:-.03em;color:var(--text)}
.grad-txt{background:linear-gradient(135deg,#0d9488,#0284c7,#4f46e5);-webkit-background-clip:text;-webkit-text-fill-color:transparent}
.lead{margin:0 0 26px;font-size:17px;color:var(--muted)}
.hero-art{background:linear-gradient(145deg,#0b1f33,#0f3554 55%,#0d5c63);border-radius:22px;padding:24px;color:#e0f2fe;box-shadow:0 20px 50px rgba(11,31,51,.18);position:relative;overflow:hidden}
.hero-art svg{width:100%;height:auto;display:block}
.hero-caption{display:flex;justify-content:space-between;align-items:center;margin-top:12px;font-size:12px;color:#99f6e4;font-weight:600}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:16px;margin:24px 0}
.kpi{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:20px 22px;box-shadow:var(--shadow);transition:border-color .2s,transform .2s}.kpi:hover{border-color:rgba(56,189,248,.45);transform:translateY(-2px)}
.kpi .lbl{font-size:12px;text-transform:uppercase;letter-spacing:.05em;color:var(--muted);font-weight:700;margin-bottom:6px}
.kpi .val{font-size:28px;font-weight:800;letter-spacing:-.02em;color:var(--text)}
.kpi .sub{font-size:13px;color:var(--muted);margin-top:4px}
.grid3{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:18px;margin:24px 0}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(340px,1fr));gap:18px;margin:24px 0}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:24px 26px;margin-bottom:20px;box-shadow:var(--shadow)}
.card h2{margin:0 0 10px;font-size:20px;letter-spacing:-.01em;display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
.card h3{margin:0 0 8px;font-size:17px}
.muted{color:var(--muted)}
.small{font-size:13px}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
.err-banner{display:none;background:rgba(239,68,68,.16);border:1px solid rgba(248,113,113,.45);color:#fca5a5;padding:12px 16px;border-radius:12px;margin:16px 0;font-size:14px;font-weight:600}
.tbl-wrap{overflow-x:auto;margin-top:12px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:700;font-size:12px;text-transform:uppercase;letter-spacing:.04em;padding:11px 12px;border-bottom:2px solid var(--border);background:var(--surface2)}
td{padding:12px;border-bottom:1px solid var(--border);vertical-align:middle}
tr:hover td{background:rgba(56,189,248,.09);transition:background .15s}
tr:last-child td{border-bottom:none}
.pill{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.18);color:#34d399}
.pill-r{background:rgba(239,68,68,.18);color:#fca5a5}
.pill-b{background:rgba(56,189,248,.16);color:#7dd3fc}
.pill-a{background:rgba(245,158,11,.18);color:#fcd34d}
.sdot{width:8px;height:8px;border-radius:50%;display:inline-block}
.sdot-g{background:#16a34a}
.sdot-r{background:#dc2626}
.input-row{display:flex;gap:10px;flex-wrap:wrap;margin-top:10px}
input[type=text],input[type=password],input[type=number],select{flex:1;min-width:220px;background:var(--surface);border:1.5px solid var(--border);color:var(--text);padding:11px 14px;border-radius:10px;font-size:14px}
input:focus,select:focus{outline:none;border-color:var(--teal);box-shadow:0 0 0 3px rgba(13,148,136,.12)}
.cmd-box{background:#0b1f33;color:#e0f2fe;border-radius:12px;padding:16px 18px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;overflow-x:auto;margin:12px 0;white-space:pre-wrap;word-break:break-all}
.tabs{display:flex;gap:8px;margin:10px 0;flex-wrap:wrap}
.tab{background:var(--surface2);border:1.5px solid var(--border);color:var(--muted);padding:8px 16px;border-radius:10px;cursor:pointer;font-weight:700;font-size:13px;transition:.15s}
.tab.active{background:var(--teal);color:#fff;border-color:var(--teal)}
.mode-box{border:2px solid var(--border);border-radius:14px;padding:16px;cursor:pointer;transition:.18s;background:var(--surface2);color:var(--text)}.mode-box:hover{border-color:var(--cyan);background:#182c4d}
.mode-box.active{border-color:var(--teal-dark);background:rgba(20,184,166,.16);box-shadow:0 0 24px rgba(20,184,166,.22)}
.smiles{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:var(--text);background:var(--surface2);border:1px solid var(--border);padding:4px 8px;border-radius:6px;cursor:pointer;display:inline-block;max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;vertical-align:middle}
.smiles:hover{border-color:var(--cyan)}
details{margin-top:14px;background:var(--surface2);border:1px solid var(--border);border-radius:12px;padding:12px 16px}
summary{cursor:pointer;font-weight:700;font-size:14px;color:var(--teal-dark)}
footer{margin-top:44px;padding-top:22px;border-top:1px solid var(--border);color:var(--muted);font-size:13px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:12px}
</style>
</head>
<body>
<header><nav class="nav">
  <a class="brand" href="/"><img src="/logo.svg" alt="CuraHash" width="38" height="38" style="border-radius:10px;box-shadow:0 0 16px rgba(45,212,191,.45)">CuraHash <small>Testnet</small></a>
  <div class="links">
    <a href="/">Accueil</a>
    <a href="/pool">Pool</a>
    <a href="/blocks">Blocs</a>
    <a class="active" href="/explorer">Explorer</a>
    <a href="/science">Science & Labos</a>
    <a href="/wallet">Web Wallet</a>
    <button type="button" id="langBtn" class="btn btn-sec btn-sm" style="margin-left:6px;padding:5px 10px" title="Français / English">EN</button>
  </div>
</nav></header>
<script>
(function(){
  const EN_EXACT={
    "Accueil":"Home","Pool Solo / PPLNS":"Solo / PPLNS Pool","Explorer Crypto":"Crypto Explorer",
    "Science & Labos":"Science & Labs","Web Wallet":"Web Wallet",
    "Commencer à miner":"Start Mining","Explorer les molécules 3D":"Explore 3D Molecules",
    "Ouvrir le Web Wallet":"Open Web Wallet","Voir l'Explorer Crypto":"Open Crypto Explorer",
    "Pool de Minage Intégrée":"Built-in Mining Pool","Configurer mon mineur":"Setup My Miner",
    "Suivre mon adresse de minage":"Track My Mining Address","Afficher mes stats":"Show My Stats",
    "Mineurs connectés en direct":"Live Connected Miners","Blocs récents trouvés par la Pool":"Recent Pool Blocks",
    "Copier la commande":"Copy Command","Copié ✓":"Copied ✓",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer","Rechercher":"Search",
    "Derniers Blocs":"Latest Blocks","Dernières Transactions & Paiements":"Latest Transactions & Payouts",
    "Portail Science & Laboratoires":"Science & Laboratory Portal","Molécules certifiées AutoDock Vina 1.2.7":"AutoDock Vina 1.2.7 Certified Molecules",
    "Télécharger Windows (.exe .zip)":"Download Windows (.exe .zip)","Télécharger Linux (.tar.gz)":"Download Linux (.tar.gz)",
    "Empreinte SHA256":"SHA256 Checksum","Code Open-Source GitHub":"GitHub Open Source",
    "Mode PPLNS (Partagé)":"PPLNS Mode (Shared)","Mode SOLO (100 % pour toi)":"SOLO Mode (100% yours)",
    "Statut":"Status","Mineur":"Miner","Puissance GPU":"GPU Hashrate","Vérifiée Pool":"Pool Verified",
    "Shares (OK / Rejetés)":"Shares (OK / Rejected)","Dernier share":"Last Share",
    "Hauteur":"Height","Hash du bloc":"Block Hash","Récompense":"Reward","Date":"Time",
    "Cible PDB":"PDB Target","Affinité Vina":"Vina Affinity","Molécule & SMILES":"Molecule & SMILES",
    "Filtres Labo":"Lab Filters","Exports":"Exports","Certifiée":"Certified","Nouvelle":"Novel",
    "Puissance Pool":"Pool Hashrate","Mineurs actifs":"Active Miners","Bloc actuel":"Current Block",
    "Difficulté réseau":"Network Difficulty","Récompense / bloc":"Block Reward",
    "Verrouiller":"Lock","Oublier":"Forget","Créer un nouveau wallet":"Create New Wallet"
  };
  const EN_SUB=[
    ["Tu mines avec les autres : chaque bloc trouvé (10 CURA) est partagé équitablement selon tes shares récents. Paiements réguliers.","You mine with the pool: each block found (10 CURA) is shared fairly by recent shares for steady payouts."],
    ["Tu mines pour toi seul : si tu trouves un bloc, tu gardes 100 % des 10 CURA","You mine solo: when you find a block, you keep 100% of the 10 CURA"],
    ["directement sur cette pool avec l'option","directly on this pool with the flag"],
    ["aucun nœud séparé à installer !","no separate node to install!"],
    ["Crée ton adresse :","Create your address:"],
    ["Télécharge le mineur (1 clic) :","Download the miner (1-click):"],
    ["Copie et lance la commande :","Copy and run the command:"],
    ["La blockchain utile qui met la puissance des GPU au service de la découverte de nouveaux antibiotiques.","The useful PoUW blockchain dedicating GPU compute to deterministic antibiotic & molecular discovery."],
    ["Chaque bloc miné évalue des molécules réelles sur de vraies protéines expérimentales (RCSB PDB).","Every mined block screens real drug-like molecules against experimental RCSB PDB proteins."],
    ["Recherche par hauteur de bloc, hash de bloc, hash de transaction ou adresse cura1...","Search by block height, block hash, transaction hash, or cura1... address"],
    ["Portefeuille non-custodial 100 % navigateur (clés privées jamais envoyées au serveur).","100% client-side non-custodial wallet (private keys never leave your browser)."],
    ["API Exchanges prêtes sur le nœud","Exchange-Ready Node APIs"],
    ["Télécharger les données scientifiques (FAIR Open Science)","Download Scientific Data (FAIR Open Science)"],
    ["Aucune molécule certifiée pour l'instant.","No certified molecules yet."],
    ["Aucun mineur connecté.","No miners connected."],
    ["actualisation…","updating…"]
  ];
  let lang=localStorage.getItem("curahash_lang")||"fr";
  function translateNode(root){
    if(lang!=="en") return;
    const w=document.createTreeWalker(root,NodeFilter.SHOW_TEXT,null);
    let n;
    while((n=w.nextNode())){
      const p=n.parentElement;
      if(!p||p.tagName==="SCRIPT"||p.tagName==="STYLE"||p.tagName==="CODE"||p.tagName==="PRE") continue;
      let t=n.nodeValue;
      const tr=t.trim();
      if(!tr) continue;
      if(EN_EXACT[tr]){ n.nodeValue=t.replace(tr,EN_EXACT[tr]); continue; }
      let nt=t;
      for(const [fr,en] of EN_SUB){ if(nt.includes(fr)) nt=nt.replace(fr,en); }
      if(nt!==t) n.nodeValue=nt;
    }
    document.querySelectorAll("input[placeholder]").forEach(el=>{
      if(el.placeholder.includes("Colle ton adresse")) el.placeholder="Paste your cura1... address";
      if(el.placeholder.includes("Rechercher")) el.placeholder="Search block height, hash, txid, or cura1... address";
    });
  }
  function applyLang(){
    const b=document.getElementById("langBtn");
    if(b) b.textContent=lang==="fr"?"EN":"FR";
    translateNode(document.body);
  }
  document.addEventListener("DOMContentLoaded",()=>{
    const b=document.getElementById("langBtn");
    if(b) b.addEventListener("click",()=>{
      lang=lang==="fr"?"en":"fr";
      localStorage.setItem("curahash_lang",lang);
      location.reload();
    });
    applyLang();
    if(lang==="en"){
      const mo=new MutationObserver(muts=>muts.forEach(m=>m.addedNodes.forEach(nd=>{if(nd.nodeType===1)translateNode(nd);})));
      mo.observe(document.body,{childList:true,subtree:true});
    }
  });
})();
</script>
<div class="wrap">
  <div id="errBox" class="err-banner">Nœud temporairement injoignable — nouvelle tentative dans 5 s…</div>

  <div style="padding:28px 0 8px">
    <h1 style="margin:0 0 6px;font-size:32px">Explorateur Blockchain CuraHash</h1>
    <p class="muted" style="margin:0">Blocs, hash de transactions, soldes d'adresses et API prêtes pour les exchanges. <em>(Les molécules sont dans <a href="/science">Science &amp; Labos</a>.)</em></p>
  </div>

  <div class="kpis">
    <div class="kpi"><div class="lbl">Hauteur de chaîne</div><div class="val" id="xHeight">--</div><div class="sub">Testnet (Chain ID 2)</div></div>
    <div class="kpi"><div class="lbl">Difficulté réseau</div><div class="val" id="xDiff">--</div><div class="sub">Cible : 60 s / bloc</div></div>
    <div class="kpi"><div class="lbl">Mempool</div><div class="val" id="xMem">--</div><div class="sub">Transactions en attente</div></div>
    <div class="kpi"><div class="lbl">Pairs P2P</div><div class="val" id="xPeers">--</div><div class="sub">Nœuds synchronisés</div></div>
  </div>

  <div class="card">
    <h2>Rechercher un bloc, un hash de transaction ou une adresse</h2>
    <div class="input-row">
      <input type="text" id="qIn" placeholder="Hauteur (ex: 44), Hash 64 hex (bloc ou tx), ou adresse cura1..." autocomplete="off">
      <button class="btn btn-primary" id="btnSearch" type="button">Rechercher</button>
    </div>
    <div id="qMsg" class="small muted" style="margin-top:10px"></div>
    <div id="qRes" style="display:none;margin-top:14px"></div>
  </div>

  <div class="card">
    <h2>Dernières Transactions &amp; Paiements Blocs</h2>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Hash Transaction</th><th>Type</th><th>De</th><th>Vers</th><th>Montant</th><th>Bloc / Conf.</th></tr></thead>
        <tbody id="txBody"><tr><td colspan="6" class="muted">Chargement des transactions…</td></tr></tbody>
      </table>
    </div>
  </div>

  <div class="card">
    <h2>Derniers Blocs</h2>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Bloc</th><th>Âge</th><th>Hash du bloc</th><th>Mineur</th><th>Tx</th><th>Récompense</th></tr></thead>
        <tbody id="blkBody"><tr><td colspan="6" class="muted">Chargement des blocs…</td></tr></tbody>
      </table>
    </div>
  </div>

  <div class="card">
    <h2>Intégration Exchanges (API Standard CEX)</h2>
    <p class="small muted" style="margin:0 0 10px">Tout exchange peut générer autant d'adresses Ed25519 <code>cura1...</code> qu'il veut hors-ligne et suivre automatiquement les dépôts, confirmations et retraits via le nœud :</p>
    <div class="cmd-box" style="margin:0">GET  /api/address/validate/:address   &rarr; Valide le checksum Bech32m avant un retrait
GET  /api/address/:address/txs        &rarr; Historique complet des dépôts/retraits + solde + nonce
GET  /api/tx/:txid                    &rarr; Statut (confirmed/mempool) + nombre de confirmations
GET  /api/block/:height_or_hash       &rarr; Bloc complet + Merkle root + toutes les transactions
POST /rpc  (method: "sendtx")         &rarr; Diffusion de transaction signée CURAHASH_TX_V2</div>
  </div>

  <footer>
    <span>CuraHash Block Explorer — 100 % transparent &amp; vérifiable</span>
    <span><a href="/api/blocks">API Blocs</a> · <a href="/api/txs/recent">API Transactions</a></span>
  </footer>
</div>
<script>
const esc=s=>String(s??"").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
function fmtAgo(ts){if(!ts)return "--";const s=Math.max(0,Math.floor(Date.now()/1000-ts));if(s<60)return s+" s";if(s<3600)return Math.floor(s/60)+" min";if(s<86400)return Math.floor(s/3600)+" h";return Math.floor(s/86400)+" j";}

async function doSearch(){
  const q=document.getElementById("qIn").value.trim();
  const msg=document.getElementById("qMsg");
  const box=document.getElementById("qRes");
  if(!q){msg.textContent="Entre une hauteur de bloc, un hash ou une adresse cura1…";box.style.display="none";return;}
  msg.textContent="Recherche en cours…"; box.style.display="none";
  try{
    if(q.startsWith("cura1")){
      const r=await fetch("/api/address/"+encodeURIComponent(q)+"/txs");
      const d=await r.json();
      msg.innerHTML=`<span style="color:#0d9488;font-weight:700">✓ Adresse trouvée</span>`;
      const rows=(d.transactions||[]).slice(0,15).map(t=>`<tr>
        <td class="small mono">${esc(String(t.txid).slice(0,22))}…</td>
        <td><span class="pill pill-b">${esc(t.type)}</span></td>
        <td class="small mono">${esc(String(t.to||"").slice(0,22))}…</td>
        <td><strong>${Number(t.amount_cura||0).toFixed(6)} tCURA</strong></td>
        <td>#${t.block_height??"--"} (${t.confirmations??0} conf.)</td>
      </tr>`).join("");
      box.innerHTML=`<div class="kpis" style="margin:0 0 12px">
        <div class="kpi"><div class="lbl">Solde confirmé</div><div class="val">${Number(d.balance_cura||0).toFixed(6)}</div><div class="sub">tCURA</div></div>
        <div class="kpi"><div class="lbl">Nonce</div><div class="val">${d.nonce??0}</div><div class="sub">Tx envoyées</div></div>
        <div class="kpi"><div class="lbl">Historique</div><div class="val">${d.count??0}</div><div class="sub">Entrées trouvées</div></div>
      </div>`+(rows?`<div class="tbl-wrap"><table><thead><tr><th>Hash</th><th>Type</th><th>Vers</th><th>Montant</th><th>Bloc</th></tr></thead><tbody>${rows}</tbody></table></div>`:"");
      box.style.display="block"; return;
    }
    if(/^[0-9]+$/.test(q)){
      const r=await fetch("/api/block/"+encodeURIComponent(q));
      if(!r.ok)throw new Error("Bloc introuvable");
      const b=await r.json();
      msg.innerHTML=`<span style="color:#0d9488;font-weight:700">✓ Bloc #${b.height} (${b.confirmations} confirmations)</span>`;
      box.innerHTML=`<div class="cmd-box" style="margin:0">Hash        : ${esc(b.hash)}
Prev Hash   : ${esc(b.prev_hash)}
Merkle Root : ${esc(b.merkle_root)}
Mineur      : ${esc(b.miner)}
Difficulté  : ${b.difficulty} | Tx: ${b.tx_count} | Paiements: ${(b.coinbase_payouts||[]).length}</div>`;
      box.style.display="block"; return;
    }
    // Try tx first, then block hash
    let r=await fetch("/api/tx/"+encodeURIComponent(q));
    if(r.ok){
      const t=await r.json();
      msg.innerHTML=`<span style="color:#0d9488;font-weight:700">✓ Transaction (${esc(t.status)}, ${t.confirmations} conf.)</span>`;
      box.innerHTML=`<div class="cmd-box" style="margin:0">TxID    : ${esc(t.txid)}
Type    : ${esc(t.type)} | Bloc #${t.block_height??"mempool"}
De      : ${esc(t.from)}
Vers    : ${esc(t.to)}
Montant : ${Number(t.amount_cura||0).toFixed(8)} tCURA (Frais: ${Number(t.fee_cura||0).toFixed(6)})</div>`;
      box.style.display="block"; return;
    }
    r=await fetch("/api/block/"+encodeURIComponent(q));
    if(r.ok){
      const b=await r.json();
      msg.innerHTML=`<span style="color:#0d9488;font-weight:700">✓ Bloc #${b.height} (${b.confirmations} conf.)</span>`;
      box.innerHTML=`<div class="cmd-box" style="margin:0">Hash: ${esc(b.hash)} | Mineur: ${esc(b.miner)} | Tx: ${b.tx_count}</div>`;
      box.style.display="block"; return;
    }
    msg.innerHTML=`<span style="color:#dc2626">Aucun bloc, transaction ou adresse trouvé pour cette recherche.</span>`;
  }catch(e){
    msg.innerHTML=`<span style="color:#dc2626">Introuvable ou nœud injoignable.</span>`;
  }
}
document.getElementById("btnSearch").addEventListener("click",doSearch);
document.getElementById("qIn").addEventListener("keydown",e=>{if(e.key==="Enter")doSearch();});

async function load(){
  try{
    const [info, blks, txs] = await Promise.all([
      fetch("/api/info").then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch("/api/blocks?limit=15").then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch("/api/txs/recent").then(r=>{if(!r.ok)throw 0;return r.json();})
    ]);
    document.getElementById("errBox").style.display="none";
    document.getElementById("xHeight").textContent="#"+(info.height??0);
    document.getElementById("xDiff").textContent=(info.difficulty??0).toLocaleString("fr-FR");
    document.getElementById("xMem").textContent=txs.mempool_count??0;
    document.getElementById("xPeers").textContent=info.peers??0;
    const tl=txs.transactions||[];
    document.getElementById("txBody").innerHTML=tl.length?tl.map(t=>`<tr>
      <td class="small mono">${esc(String(t.txid).slice(0,22))}…</td>
      <td><span class="pill ${t.type==="Coinbase"?"pill-g":"pill-b"}">${esc(t.type)}</span></td>
      <td class="small mono muted">${esc(String(t.from||"").slice(0,18))}</td>
      <td class="small mono">${esc(String(t.to||"").slice(0,18))}…</td>
      <td><strong>${Number(t.amount_cura||0).toFixed(4)} tCURA</strong></td>
      <td class="small">#${t.block_height??"mempool"} · ${t.confirmations??0} conf.</td>
    </tr>`).join(""):`<tr><td colspan="6" class="muted">Aucune transaction récente.</td></tr>`;
    const bs=blks.blocks||[];
    document.getElementById("blkBody").innerHTML=bs.length?bs.map(b=>`<tr>
      <td><strong>#${b.height}</strong></td>
      <td class="muted">il y a ${fmtAgo(b.timestamp)}</td>
      <td class="small mono">${esc((b.hash||"").slice(0,24))}…</td>
      <td class="small mono muted">${esc((b.miner||"").slice(0,20))}…</td>
      <td>${b.tx_count??0}</td>
      <td><span class="pill pill-g">${Number(b.reward_cura??10).toFixed(1)} tCURA</span></td>
    </tr>`).join(""):`<tr><td colspan="6" class="muted">Aucun bloc pour l'instant.</td></tr>`;
  }catch(e){
    document.getElementById("errBox").style.display="block";
  }
}
load(); setInterval(load, 6000);
</script>
<script src="/i18n.js"></script></body></html>"##;

const SCIENCE_HTML: &str = r##"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Portail Science &amp; Labos — CuraHash (CURA)</title>
<style>
:root{
  --bg:#060d18; --surface:#0c1729; --surface2:#13233d; --border:#1e3557;
  --text:#f1f5f9; --muted:#94a3b8; --teal:#14b8a6; --teal-dark:#2dd4bf;
  --cyan:#38bdf8; --indigo:#818cf8; --amber:#f59e0b; --red:#f87171;
  --shadow:0 12px 36px rgba(0,0,0,.45); --radius:16px;
}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.6;background:radial-gradient(1200px 500px at 85% -10%,rgba(2,132,199,.12),transparent 60%),radial-gradient(900px 450px at 10% 0%,rgba(13,148,136,.10),transparent 55%),var(--bg);color:var(--text)}
a{color:var(--cyan);text-decoration:none}
a:hover{text-decoration:underline}
.wrap{max-width:1180px;margin:0 auto;padding:0 22px 72px}
header{position:sticky;top:0;z-index:30;background:rgba(6,13,24,.88);backdrop-filter:blur(16px);border-bottom:1px solid var(--border)}
.nav{max-width:1180px;margin:0 auto;padding:14px 22px;display:flex;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:19px;color:var(--text);letter-spacing:-.02em}
.brand .logo-ring{width:28px;height:28px;border-radius:9px;background:linear-gradient(135deg,#0d9488,#0284c7);display:grid;place-items:center;color:#fff;font-size:14px;font-weight:900;box-shadow:0 4px 12px rgba(13,148,136,.3)}
.brand small{font-weight:700;font-size:11px;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.3);padding:3px 9px;border-radius:999px;letter-spacing:.03em;text-transform:uppercase}
.links{display:flex;align-items:center;gap:4px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px;transition:.15s}
.links a:hover{color:var(--text);background:var(--surface2);text-decoration:none}
.links a.active{color:#fff;background:linear-gradient(135deg,#0d9488,#0284c7);box-shadow:0 4px 12px rgba(2,132,199,.22);text-decoration:none}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;padding:11px 20px;border-radius:11px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid transparent;transition:.18s;text-decoration:none}
.btn-primary{background:linear-gradient(135deg,#0d9488,#0284c7);color:#fff;box-shadow:0 6px 18px rgba(13,148,136,.25)}
.btn-primary:hover{transform:translateY(-1px);box-shadow:0 8px 22px rgba(2,132,199,.32);text-decoration:none}
.btn-sec{background:var(--surface);color:var(--text);border-color:var(--border)}
.btn-sec:hover{border-color:var(--cyan);background:var(--surface2);text-decoration:none}
.btn-sm{padding:6px 12px;font-size:13px;border-radius:8px}
.hero-grid{display:grid;grid-template-columns:1.25fr 1fr;gap:36px;align-items:center;padding:48px 0 28px}
@media(max-width:860px){.hero-grid{grid-template-columns:1fr;padding:30px 0 18px}}
.status-pill{display:inline-flex;align-items:center;gap:8px;font-size:13px;font-weight:700;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.35);padding:5px 14px;border-radius:999px;margin-bottom:16px}
.status-pill .pulse{width:9px;height:9px;border-radius:50%;background:#10b981;box-shadow:0 0 10px #10b981;animation:navPulse 1.5s infinite}@keyframes navPulse{0%,100%{transform:scale(1);opacity:1}50%{transform:scale(.75);opacity:.4}}
h1{margin:0 0 14px;font-size:clamp(30px,4.2vw,46px);line-height:1.12;letter-spacing:-.03em;color:var(--text)}
.grad-txt{background:linear-gradient(135deg,#0d9488,#0284c7,#4f46e5);-webkit-background-clip:text;-webkit-text-fill-color:transparent}
.lead{margin:0 0 26px;font-size:17px;color:var(--muted)}
.hero-art{background:linear-gradient(145deg,#0b1f33,#0f3554 55%,#0d5c63);border-radius:22px;padding:24px;color:#e0f2fe;box-shadow:0 20px 50px rgba(11,31,51,.18);position:relative;overflow:hidden}
.hero-art svg{width:100%;height:auto;display:block}
.hero-caption{display:flex;justify-content:space-between;align-items:center;margin-top:12px;font-size:12px;color:#99f6e4;font-weight:600}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:16px;margin:24px 0}
.kpi{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:20px 22px;box-shadow:var(--shadow);transition:border-color .2s,transform .2s}.kpi:hover{border-color:rgba(56,189,248,.45);transform:translateY(-2px)}
.kpi .lbl{font-size:12px;text-transform:uppercase;letter-spacing:.05em;color:var(--muted);font-weight:700;margin-bottom:6px}
.kpi .val{font-size:28px;font-weight:800;letter-spacing:-.02em;color:var(--text)}
.kpi .sub{font-size:13px;color:var(--muted);margin-top:4px}
.grid3{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:18px;margin:24px 0}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(340px,1fr));gap:18px;margin:24px 0}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:24px 26px;margin-bottom:20px;box-shadow:var(--shadow)}
.card h2{margin:0 0 10px;font-size:20px;letter-spacing:-.01em;display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
.card h3{margin:0 0 8px;font-size:17px}
.muted{color:var(--muted)}
.small{font-size:13px}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
.err-banner{display:none;background:rgba(239,68,68,.16);border:1px solid rgba(248,113,113,.45);color:#fca5a5;padding:12px 16px;border-radius:12px;margin:16px 0;font-size:14px;font-weight:600}
.tbl-wrap{overflow-x:auto;margin-top:12px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:700;font-size:12px;text-transform:uppercase;letter-spacing:.04em;padding:11px 12px;border-bottom:2px solid var(--border);background:var(--surface2)}
td{padding:12px;border-bottom:1px solid var(--border);vertical-align:middle}
tr:hover td{background:rgba(56,189,248,.09);transition:background .15s}
tr:last-child td{border-bottom:none}
.pill{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.18);color:#34d399}
.pill-r{background:rgba(239,68,68,.18);color:#fca5a5}
.pill-b{background:rgba(56,189,248,.16);color:#7dd3fc}
.pill-a{background:rgba(245,158,11,.18);color:#fcd34d}
.sdot{width:8px;height:8px;border-radius:50%;display:inline-block}
.sdot-g{background:#16a34a}
.sdot-r{background:#dc2626}
.input-row{display:flex;gap:10px;flex-wrap:wrap;margin-top:10px}
input[type=text],input[type=password],input[type=number],select{flex:1;min-width:220px;background:var(--surface);border:1.5px solid var(--border);color:var(--text);padding:11px 14px;border-radius:10px;font-size:14px}
input:focus,select:focus{outline:none;border-color:var(--teal);box-shadow:0 0 0 3px rgba(13,148,136,.12)}
.cmd-box{background:#0b1f33;color:#e0f2fe;border-radius:12px;padding:16px 18px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;overflow-x:auto;margin:12px 0;white-space:pre-wrap;word-break:break-all}
.tabs{display:flex;gap:8px;margin:10px 0;flex-wrap:wrap}
.tab{background:var(--surface2);border:1.5px solid var(--border);color:var(--muted);padding:8px 16px;border-radius:10px;cursor:pointer;font-weight:700;font-size:13px;transition:.15s}
.tab.active{background:var(--teal);color:#fff;border-color:var(--teal)}
.mode-box{border:2px solid var(--border);border-radius:14px;padding:16px;cursor:pointer;transition:.18s;background:var(--surface2);color:var(--text)}.mode-box:hover{border-color:var(--cyan);background:#182c4d}
.mode-box.active{border-color:var(--teal-dark);background:rgba(20,184,166,.16);box-shadow:0 0 24px rgba(20,184,166,.22)}
.smiles{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:var(--text);background:var(--surface2);border:1px solid var(--border);padding:4px 8px;border-radius:6px;cursor:pointer;display:inline-block;max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;vertical-align:middle}
.smiles:hover{border-color:var(--cyan)}
details{margin-top:14px;background:var(--surface2);border:1px solid var(--border);border-radius:12px;padding:12px 16px}
summary{cursor:pointer;font-weight:700;font-size:14px;color:var(--teal-dark)}
footer{margin-top:44px;padding-top:22px;border-top:1px solid var(--border);color:var(--muted);font-size:13px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:12px}
</style>
</head>
<body>
<header><nav class="nav">
  <a class="brand" href="/"><img src="/logo.svg" alt="CuraHash" width="38" height="38" style="border-radius:10px;box-shadow:0 0 16px rgba(45,212,191,.45)">CuraHash <small>Testnet</small></a>
  <div class="links">
    <a href="/">Accueil</a>
    <a href="/pool">Pool</a>
    <a href="/blocks">Blocs</a>
    <a href="/explorer">Explorer</a>
    <a class="active" href="/science">Science & Labos</a>
    <a href="/wallet">Web Wallet</a>
    <button type="button" id="langBtn" class="btn btn-sec btn-sm" style="margin-left:6px;padding:5px 10px" title="Français / English">EN</button>
  </div>
</nav></header>
<script>
(function(){
  const EN_EXACT={
    "Accueil":"Home","Pool Solo / PPLNS":"Solo / PPLNS Pool","Explorer Crypto":"Crypto Explorer",
    "Science & Labos":"Science & Labs","Web Wallet":"Web Wallet",
    "Commencer à miner":"Start Mining","Explorer les molécules 3D":"Explore 3D Molecules",
    "Ouvrir le Web Wallet":"Open Web Wallet","Voir l'Explorer Crypto":"Open Crypto Explorer",
    "Pool de Minage Intégrée":"Built-in Mining Pool","Configurer mon mineur":"Setup My Miner",
    "Suivre mon adresse de minage":"Track My Mining Address","Afficher mes stats":"Show My Stats",
    "Mineurs connectés en direct":"Live Connected Miners","Blocs récents trouvés par la Pool":"Recent Pool Blocks",
    "Copier la commande":"Copy Command","Copié ✓":"Copied ✓",
    "Explorateur Blockchain CuraHash":"CuraHash Blockchain Explorer","Rechercher":"Search",
    "Derniers Blocs":"Latest Blocks","Dernières Transactions & Paiements":"Latest Transactions & Payouts",
    "Portail Science & Laboratoires":"Science & Laboratory Portal","Molécules certifiées AutoDock Vina 1.2.7":"AutoDock Vina 1.2.7 Certified Molecules",
    "Télécharger Windows (.exe .zip)":"Download Windows (.exe .zip)","Télécharger Linux (.tar.gz)":"Download Linux (.tar.gz)",
    "Empreinte SHA256":"SHA256 Checksum","Code Open-Source GitHub":"GitHub Open Source",
    "Mode PPLNS (Partagé)":"PPLNS Mode (Shared)","Mode SOLO (100 % pour toi)":"SOLO Mode (100% yours)",
    "Statut":"Status","Mineur":"Miner","Puissance GPU":"GPU Hashrate","Vérifiée Pool":"Pool Verified",
    "Shares (OK / Rejetés)":"Shares (OK / Rejected)","Dernier share":"Last Share",
    "Hauteur":"Height","Hash du bloc":"Block Hash","Récompense":"Reward","Date":"Time",
    "Cible PDB":"PDB Target","Affinité Vina":"Vina Affinity","Molécule & SMILES":"Molecule & SMILES",
    "Filtres Labo":"Lab Filters","Exports":"Exports","Certifiée":"Certified","Nouvelle":"Novel",
    "Puissance Pool":"Pool Hashrate","Mineurs actifs":"Active Miners","Bloc actuel":"Current Block",
    "Difficulté réseau":"Network Difficulty","Récompense / bloc":"Block Reward",
    "Verrouiller":"Lock","Oublier":"Forget","Créer un nouveau wallet":"Create New Wallet"
  };
  const EN_SUB=[
    ["Tu mines avec les autres : chaque bloc trouvé (10 CURA) est partagé équitablement selon tes shares récents. Paiements réguliers.","You mine with the pool: each block found (10 CURA) is shared fairly by recent shares for steady payouts."],
    ["Tu mines pour toi seul : si tu trouves un bloc, tu gardes 100 % des 10 CURA","You mine solo: when you find a block, you keep 100% of the 10 CURA"],
    ["directement sur cette pool avec l'option","directly on this pool with the flag"],
    ["aucun nœud séparé à installer !","no separate node to install!"],
    ["Crée ton adresse :","Create your address:"],
    ["Télécharge le mineur (1 clic) :","Download the miner (1-click):"],
    ["Copie et lance la commande :","Copy and run the command:"],
    ["La blockchain utile qui met la puissance des GPU au service de la découverte de nouveaux antibiotiques.","The useful PoUW blockchain dedicating GPU compute to deterministic antibiotic & molecular discovery."],
    ["Chaque bloc miné évalue des molécules réelles sur de vraies protéines expérimentales (RCSB PDB).","Every mined block screens real drug-like molecules against experimental RCSB PDB proteins."],
    ["Recherche par hauteur de bloc, hash de bloc, hash de transaction ou adresse cura1...","Search by block height, block hash, transaction hash, or cura1... address"],
    ["Portefeuille non-custodial 100 % navigateur (clés privées jamais envoyées au serveur).","100% client-side non-custodial wallet (private keys never leave your browser)."],
    ["API Exchanges prêtes sur le nœud","Exchange-Ready Node APIs"],
    ["Télécharger les données scientifiques (FAIR Open Science)","Download Scientific Data (FAIR Open Science)"],
    ["Aucune molécule certifiée pour l'instant.","No certified molecules yet."],
    ["Aucun mineur connecté.","No miners connected."],
    ["actualisation…","updating…"]
  ];
  let lang=localStorage.getItem("curahash_lang")||"fr";
  function translateNode(root){
    if(lang!=="en") return;
    const w=document.createTreeWalker(root,NodeFilter.SHOW_TEXT,null);
    let n;
    while((n=w.nextNode())){
      const p=n.parentElement;
      if(!p||p.tagName==="SCRIPT"||p.tagName==="STYLE"||p.tagName==="CODE"||p.tagName==="PRE") continue;
      let t=n.nodeValue;
      const tr=t.trim();
      if(!tr) continue;
      if(EN_EXACT[tr]){ n.nodeValue=t.replace(tr,EN_EXACT[tr]); continue; }
      let nt=t;
      for(const [fr,en] of EN_SUB){ if(nt.includes(fr)) nt=nt.replace(fr,en); }
      if(nt!==t) n.nodeValue=nt;
    }
    document.querySelectorAll("input[placeholder]").forEach(el=>{
      if(el.placeholder.includes("Colle ton adresse")) el.placeholder="Paste your cura1... address";
      if(el.placeholder.includes("Rechercher")) el.placeholder="Search block height, hash, txid, or cura1... address";
    });
  }
  function applyLang(){
    const b=document.getElementById("langBtn");
    if(b) b.textContent=lang==="fr"?"EN":"FR";
    translateNode(document.body);
  }
  document.addEventListener("DOMContentLoaded",()=>{
    const b=document.getElementById("langBtn");
    if(b) b.addEventListener("click",()=>{
      lang=lang==="fr"?"en":"fr";
      localStorage.setItem("curahash_lang",lang);
      location.reload();
    });
    applyLang();
    if(lang==="en"){
      const mo=new MutationObserver(muts=>muts.forEach(m=>m.addedNodes.forEach(nd=>{if(nd.nodeType===1)translateNode(nd);})));
      mo.observe(document.body,{childList:true,subtree:true});
    }
  });
})();
</script>
<div class="wrap">
  <div id="errBox" class="err-banner">Nœud temporairement injoignable — nouvelle tentative dans 5 s…</div>

  <div style="padding:28px 0 8px">
    <h1 style="margin:0 0 6px;font-size:32px">Portail Scientifique &amp; Laboratoires (FAIR)</h1>
    <p class="muted" style="margin:0">Candidats moléculaires certifiés par AutoDock Vina 1.2.7, poses 3D <code>.SDF</code> pour PyMOL/ChimeraX et liens d'analogues achetables PubChem / ZINC20.</p>
  </div>

  <div class="grid3">
    <div class="card">
      <h3>Pack 3D Multi-SDF</h3>
      <p class="small muted">Toutes les poses 3D certifiées dans un seul fichier prêt à ouvrir dans PyMOL, ChimeraX ou Schrödinger.</p>
      <a class="btn btn-primary btn-sm" href="/api/certified.sdf">Télécharger .SDF</a>
    </div>
    <div class="card">
      <h3>Bundle FAIR JSON + BibTeX</h3>
      <p class="small muted">Manifeste complet : InChIKey, empreintes SHA256 des 5 cibles PDB OMS et benchmark ChEMBL ROC-AUC 1,000.</p>
      <a class="btn btn-sec btn-sm" href="/api/certified/bundle.json">Télécharger JSON</a>
    </div>
    <div class="card">
      <h3>Exports CSV &amp; Campagnes</h3>
      <p class="small muted">Tableur CSV de toutes les découvertes, ou soumission d'une cible labo privée dans le Web Wallet.</p>
      <div style="display:flex;gap:8px;flex-wrap:wrap">
        <a class="btn btn-sec btn-sm" href="/api/discoveries.csv">Export CSV</a>
        <a class="btn btn-sec btn-sm" href="/wallet">Soumettre une cible</a>
      </div>
    </div>
  </div>

  <div class="card">
    <h2><span>Molécules certifiées AutoDock Vina 1.2.7</span><span class="pill pill-g" id="certMeta">Chargement…</span></h2>
    <p class="small muted" style="margin:0 0 8px"><strong>Plus le score Vina est négatif, plus la liaison est forte.</strong> Clique sur un SMILES pour le copier.</p>
    <div class="tbl-wrap">
      <table>
        <thead><tr>
          <th>Statut</th>
          <th>Cible PDB</th>
          <th>Score Vina</th>
          <th>Famille &amp; SMILES</th>
          <th>Filtres Médicinaux</th>
          <th>3D &amp; Achat Labo</th>
        </tr></thead>
        <tbody id="certBody"><tr><td colspan="6" class="muted">Chargement des molécules…</td></tr></tbody>
      </table>
    </div>
  </div>

  <footer>
    <span>CuraHash Open Science — Standard FAIR (CC0 / MIT)</span>
    <span><a href="/api/certified.sdf">curahash_certified_3d.sdf</a> · <a href="/api/certified/bundle.json">bundle.json</a></span>
  </footer>
</div>
<script>
const esc=s=>String(s??"").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
window.copySmi=(el,s)=>{navigator.clipboard?.writeText(s);const p=el.textContent;el.textContent="Copié ✓";setTimeout(()=>el.textContent=p,1200);};
async function load(){
  try{
    const cert=await fetch("/api/certified").then(r=>{if(!r.ok)throw 0;return r.json();});
    document.getElementById("errBox").style.display="none";
    const mols=cert.molecules||[];
    document.getElementById("certMeta").textContent=(cert.lab_certified??0)+" certifiées / "+mols.length+" analysées";
    document.getElementById("certBody").innerHTML=mols.length?mols.map(m=>{
      const badge=m.lab_certified?`<span class="pill pill-g">✓ Certifiée</span>`:`<span class="pill pill-a">Analysée</span>`;
      const filt=`${m.pains_clean?"✓":"✗"} PAINS · ${m.brenk_clean?"✓":"✗"} Brenk · ${m.veber_pass?"✓":"✗"} Veber`;
      const pc=m.pubchem_url?`<a class="btn btn-sec btn-sm" target="_blank" rel="noopener" href="${esc(m.pubchem_url)}">PubChem #${m.pubchem_analog_cid}</a>`:"";
      const zn=m.zinc20_search_url?`<a class="btn btn-sec btn-sm" target="_blank" rel="noopener" href="${esc(m.zinc20_search_url)}">ZINC20</a>`:"";
      const nov=m.novel_entity?`<span class="pill pill-b" style="margin-left:6px">Nouvelle</span>`:"";
      return `<tr>
        <td>${badge}</td>
        <td><strong>${esc(m.pdb_id)}</strong><div class="small muted">${esc(m.target_id)}</div></td>
        <td><strong style="color:#0d9488">${Number(m.vina_kcal).toFixed(2)} kcal/mol</strong><div class="small muted">QED ${Number(m.qed||0).toFixed(2)}${m.sa_score?` · SA ${Number(m.sa_score).toFixed(1)}`:""}</div></td>
        <td><strong>${esc(m.scaffold)}</strong>${nov}<div style="margin-top:4px"><span class="smiles" title="Cliquer pour copier" onclick="copySmi(this,decodeURIComponent('${encodeURIComponent(m.smiles||"")}'))">${esc(m.smiles)}</span></div></td>
        <td class="small">${filt}<div class="muted mono" style="font-size:11px">${esc(m.inchikey||"")}</div></td>
        <td><div style="display:flex;gap:6px;flex-wrap:wrap"><a class="btn btn-primary btn-sm" href="${esc(m.sdf_url)}">.SDF 3D</a>${pc}${zn}</div></td>
      </tr>`;
    }).join(""):`<tr><td colspan="6" class="muted">Aucune molécule certifiée pour l'instant.</td></tr>`;
  }catch(e){
    document.getElementById("errBox").style.display="block";
  }
}
load();
</script>
<script src="/i18n.js"></script></body></html>"##;

const WALLET_HTML: &str = r##"<!doctype html>
<html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>Web Wallet Non-Custodial — CuraHash (CURA)</title>
<style>
:root{
  --bg:#060d18; --surface:#0c1729; --surface2:#13233d; --border:#1e3557;
  --text:#f1f5f9; --muted:#94a3b8; --teal:#14b8a6; --teal-dark:#2dd4bf;
  --cyan:#38bdf8; --indigo:#818cf8; --amber:#f59e0b; --red:#f87171;
  --shadow:0 12px 36px rgba(0,0,0,.45); --radius:16px;
}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.6;background:radial-gradient(1200px 500px at 85% -10%,rgba(2,132,199,.12),transparent 60%),radial-gradient(900px 450px at 10% 0%,rgba(13,148,136,.10),transparent 55%),var(--bg);color:var(--text)}
a{color:var(--cyan);text-decoration:none}
a:hover{text-decoration:underline}
.wrap{max-width:1180px;margin:0 auto;padding:0 22px 72px}
header{position:sticky;top:0;z-index:30;background:rgba(6,13,24,.88);backdrop-filter:blur(16px);border-bottom:1px solid var(--border)}
.nav{max-width:1180px;margin:0 auto;padding:14px 22px;display:flex;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:19px;color:var(--text);letter-spacing:-.02em}
.brand .logo-ring{width:28px;height:28px;border-radius:9px;background:linear-gradient(135deg,#0d9488,#0284c7);display:grid;place-items:center;color:#fff;font-size:14px;font-weight:900;box-shadow:0 4px 12px rgba(13,148,136,.3)}
.brand small{font-weight:700;font-size:11px;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.3);padding:3px 9px;border-radius:999px;letter-spacing:.03em;text-transform:uppercase}
.links{display:flex;align-items:center;gap:4px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px;transition:.15s}
.links a:hover{color:var(--text);background:var(--surface2);text-decoration:none}
.links a.active{color:#fff;background:linear-gradient(135deg,#0d9488,#0284c7);box-shadow:0 4px 12px rgba(2,132,199,.22);text-decoration:none}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;padding:11px 20px;border-radius:11px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid transparent;transition:.18s;text-decoration:none}
.btn-primary{background:linear-gradient(135deg,#0d9488,#0284c7);color:#fff;box-shadow:0 6px 18px rgba(13,148,136,.25)}
.btn-primary:hover{transform:translateY(-1px);box-shadow:0 8px 22px rgba(2,132,199,.32);text-decoration:none}
.btn-sec{background:var(--surface);color:var(--text);border-color:var(--border)}
.btn-sec:hover{border-color:var(--cyan);background:var(--surface2);text-decoration:none}
.btn-sm{padding:6px 12px;font-size:13px;border-radius:8px}
.hero-grid{display:grid;grid-template-columns:1.25fr 1fr;gap:36px;align-items:center;padding:48px 0 28px}
@media(max-width:860px){.hero-grid{grid-template-columns:1fr;padding:30px 0 18px}}
.status-pill{display:inline-flex;align-items:center;gap:8px;font-size:13px;font-weight:700;color:#2dd4bf;background:rgba(20,184,166,.16);border:1px solid rgba(45,212,191,.35);padding:5px 14px;border-radius:999px;margin-bottom:16px}
.status-pill .pulse{width:9px;height:9px;border-radius:50%;background:#10b981;box-shadow:0 0 10px #10b981;animation:navPulse 1.5s infinite}@keyframes navPulse{0%,100%{transform:scale(1);opacity:1}50%{transform:scale(.75);opacity:.4}}
h1{margin:0 0 14px;font-size:clamp(30px,4.2vw,46px);line-height:1.12;letter-spacing:-.03em;color:var(--text)}
.grad-txt{background:linear-gradient(135deg,#0d9488,#0284c7,#4f46e5);-webkit-background-clip:text;-webkit-text-fill-color:transparent}
.lead{margin:0 0 26px;font-size:17px;color:var(--muted)}
.hero-art{background:linear-gradient(145deg,#0b1f33,#0f3554 55%,#0d5c63);border-radius:22px;padding:24px;color:#e0f2fe;box-shadow:0 20px 50px rgba(11,31,51,.18);position:relative;overflow:hidden}
.hero-art svg{width:100%;height:auto;display:block}
.hero-caption{display:flex;justify-content:space-between;align-items:center;margin-top:12px;font-size:12px;color:#99f6e4;font-weight:600}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:16px;margin:24px 0}
.kpi{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:20px 22px;box-shadow:var(--shadow);transition:border-color .2s,transform .2s}.kpi:hover{border-color:rgba(56,189,248,.45);transform:translateY(-2px)}
.kpi .lbl{font-size:12px;text-transform:uppercase;letter-spacing:.05em;color:var(--muted);font-weight:700;margin-bottom:6px}
.kpi .val{font-size:28px;font-weight:800;letter-spacing:-.02em;color:var(--text)}
.kpi .sub{font-size:13px;color:var(--muted);margin-top:4px}
.grid3{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:18px;margin:24px 0}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(340px,1fr));gap:18px;margin:24px 0}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:24px 26px;margin-bottom:20px;box-shadow:var(--shadow)}
.card h2{margin:0 0 10px;font-size:20px;letter-spacing:-.01em;display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
.card h3{margin:0 0 8px;font-size:17px}
.muted{color:var(--muted)}
.small{font-size:13px}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
.err-banner{display:none;background:rgba(239,68,68,.16);border:1px solid rgba(248,113,113,.45);color:#fca5a5;padding:12px 16px;border-radius:12px;margin:16px 0;font-size:14px;font-weight:600}
.tbl-wrap{overflow-x:auto;margin-top:12px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:700;font-size:12px;text-transform:uppercase;letter-spacing:.04em;padding:11px 12px;border-bottom:2px solid var(--border);background:var(--surface2)}
td{padding:12px;border-bottom:1px solid var(--border);vertical-align:middle}
tr:hover td{background:rgba(56,189,248,.09);transition:background .15s}
tr:last-child td{border-bottom:none}
.pill{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.18);color:#34d399}
.pill-r{background:rgba(239,68,68,.18);color:#fca5a5}
.pill-b{background:rgba(56,189,248,.16);color:#7dd3fc}
.pill-a{background:rgba(245,158,11,.18);color:#fcd34d}
.sdot{width:8px;height:8px;border-radius:50%;display:inline-block}
.sdot-g{background:#16a34a}
.sdot-r{background:#dc2626}
.input-row{display:flex;gap:10px;flex-wrap:wrap;margin-top:10px}
input[type=text],input[type=password],input[type=number],select{flex:1;min-width:220px;background:var(--surface);border:1.5px solid var(--border);color:var(--text);padding:11px 14px;border-radius:10px;font-size:14px}
input:focus,select:focus{outline:none;border-color:var(--teal);box-shadow:0 0 0 3px rgba(13,148,136,.12)}
.cmd-box{background:#0b1f33;color:#e0f2fe;border-radius:12px;padding:16px 18px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;overflow-x:auto;margin:12px 0;white-space:pre-wrap;word-break:break-all}
.tabs{display:flex;gap:8px;margin:10px 0;flex-wrap:wrap}
.tab{background:var(--surface2);border:1.5px solid var(--border);color:var(--muted);padding:8px 16px;border-radius:10px;cursor:pointer;font-weight:700;font-size:13px;transition:.15s}
.tab.active{background:var(--teal);color:#fff;border-color:var(--teal)}
.mode-box{border:2px solid var(--border);border-radius:14px;padding:16px;cursor:pointer;transition:.18s;background:var(--surface2);color:var(--text)}.mode-box:hover{border-color:var(--cyan);background:#182c4d}
.mode-box.active{border-color:var(--teal-dark);background:rgba(20,184,166,.16);box-shadow:0 0 24px rgba(20,184,166,.22)}
.smiles{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:var(--text);background:var(--surface2);border:1px solid var(--border);padding:4px 8px;border-radius:6px;cursor:pointer;display:inline-block;max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;vertical-align:middle}
.smiles:hover{border-color:var(--cyan)}
details{margin-top:14px;background:var(--surface2);border:1px solid var(--border);border-radius:12px;padding:12px 16px}
summary{cursor:pointer;font-weight:700;font-size:14px;color:var(--teal-dark)}
footer{margin-top:44px;padding-top:22px;border-top:1px solid var(--border);color:var(--muted);font-size:13px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:12px}

input,textarea,select{width:100%;background:#081120 !important;border:1.5px solid #1e3557 !important;color:#f1f5f9 !important;padding:11px 14px;border-radius:10px;font-size:14px;font-family:inherit}
input::placeholder,textarea::placeholder{color:#64748b}
input:focus,textarea:focus,select:focus{outline:none;border-color:#2dd4bf !important;box-shadow:0 0 0 3px rgba(45,212,191,.18)}
input[type=file]{padding:8px;cursor:pointer}
button{display:inline-flex;align-items:center;justify-content:center;gap:6px;padding:10px 18px;border-radius:10px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid rgba(45,212,191,.35);background:linear-gradient(135deg,#0d9488,#0284c7);color:#f8fafc;transition:.16s}
button:hover{filter:brightness(1.12);transform:translateY(-1px)}
button.sec{background:#13233d !important;color:#e2e8f0 !important;border:1px solid #26426b !important}
button.sec:hover{background:#1c3256 !important;border-color:#38bdf8 !important}
button.danger{background:rgba(239,68,68,.18) !important;color:#fca5a5 !important;border:1px solid rgba(248,113,113,.45) !important}
button.danger:hover{background:rgba(239,68,68,.32) !important}
.row{display:flex;gap:10px;flex-wrap:wrap;margin-top:12px;align-items:center}
.box{background:#081120;border:1px solid #1e3557;border-radius:10px;padding:12px 14px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;color:#e2e8f0;word-break:break-all;margin-top:6px}
.warn{background:rgba(245,158,11,.12);border:1px solid rgba(245,158,11,.38);color:#fde68a;padding:14px 16px;border-radius:12px;margin:18px 0;font-size:13.5px}
label{display:block;font-size:13px;font-weight:600;color:#94a3b8;margin-top:10px;margin-bottom:4px}
.msg{margin-top:12px;font-size:14px}
.vault-item{display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap;padding:12px 14px;background:#081120;border:1.5px solid #1e3557;border-radius:12px;margin-top:8px}
.vault-item.active{border-color:#2dd4bf;background:rgba(20,184,166,.12)}
</style></head><body>
<nav class="nav">
  <div class="brand"><span class="dot"></span>CuraHash <span style="color:var(--accent)">WEB WALLET</span></div>
  <div class="links">
    <a href="/">Projet</a>
    <a href="/pool">Pool</a>
    <a href="/blocks">Blocs</a>
    <a href="/explorer">Explorer</a>
    <a href="/science">Science &amp; Labos</a>
    <a href="/wallet" class="cta active">Web Wallet</a>
  </div>
</nav>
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
</script><script src="/i18n.js"></script></body></html>"##;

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

