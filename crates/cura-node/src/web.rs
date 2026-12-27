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
        .route("/theme.css", get(theme_css))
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
<title>Mon Tableau de Bord Mineur — CuraHash</title>
<link rel="stylesheet" href="/theme.css">
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-tag">Testnet</span>
    </a>
    <div class="ch-links">
      <a href="/" class="">Accueil</a>
      <a href="/pool" class="active">Minage</a>
      <a href="/blocks" class="">Blocs</a>
      <a href="/explorer" class="">Explorateur</a>
      <a href="/science" class="">Science</a>
      <a href="/wallet" class="">Wallet</a>
      <a href="https://github.com/Curahash/curahash#readme" target="_blank" rel="noopener">Docs</a>
    </div>
    <div class="ch-nav-right">
      <span class="ch-net-pill" id="chNetPill" title="État du réseau CuraHash"><span class="ch-dot"></span><span id="chNetHeight">En ligne</span></span>
      <a class="ch-btn ch-btn-primary ch-btn-sm" href="/pool">Commencer à miner</a>
    </div>
  </nav>
</header>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <a class="small" href="/pool">← Retour à la Pool globale</a>
      <h1 style="margin-top:4px">Statistiques Personnelles Mineur</h1>
      <p class="mono" id="mAddrLabel">—</p>
    </div>
    <div class="ch-search-row" style="min-width:300px">
      <input class="ch-input mono" id="mAddrInput" placeholder="Changer d'adresse cura1…" onkeydown="if(event.key==='Enter')goMiner()">
      <button class="ch-btn ch-btn-primary" onclick="goMiner()">Charger</button>
    </div>
  </div>

  <div class="ch-kpi-grid ch-kpi-grid-5">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Solde Confirmé</div><div class="ch-kpi-val c-green" id="mBal">—</div><div class="ch-kpi-sub">On-chain</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Part Testnet → Mainnet</div><div class="ch-kpi-val c-teal" id="mTnEst">—</div><div class="ch-kpi-sub" id="mTnPct">Prorata 210 000 CURA</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hashrate Personnel</div><div class="ch-kpi-val c-cyan" id="mHash">—</div><div class="ch-kpi-sub" id="mWCount">— workers</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Part PPLNS / Mode</div><div class="ch-kpi-val" id="mShare">—</div><div class="ch-kpi-sub" id="mModeSub">Fenêtre 500 shares</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Meilleure Affinité</div><div class="ch-kpi-val c-purple" id="mBestAff">—</div><div class="ch-kpi-sub">MolHash-V2</div></div>
  </div>

  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head"><h2 class="ch-card-title">Mes Workers</h2></div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead><tr><th>Statut</th><th>Worker</th><th>Mode</th><th>Hashrate</th><th>Shares OK / Rej</th><th>Diff Share</th><th>Meilleure Affinité</th><th>Activité</th></tr></thead>
        <tbody id="mWorkers"><tr><td colspan="8" class="muted">Chargement…</td></tr></tbody>
      </table>
    </div>
  </section>

  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head"><h2 class="ch-card-title">Historique des Paiements &amp; Récompenses Récentes</h2></div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead><tr><th>Bloc</th><th>Type</th><th>Montant</th><th>Date</th></tr></thead>
        <tbody id="mPays"><tr><td colspan="4" class="muted">Chargement…</td></tr></tbody>
      </table>
    </div>
  </section>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <a class="ch-brand" href="/" style="margin-bottom:10px">
        <img src="/logo.svg" alt="CuraHash"><span>CuraHash</span>
      </a>
      <p class="muted small" style="max-width:320px;margin:8px 0 0">
        Blockchain Proof-of-Useful-Work dédiée au criblage moléculaire déterministe (MolHash-V2 · 10 cibles PDB · certification AutoDock Vina 1.2.7). Les candidats calculés <em>in silico</em> ne constituent pas des médicaments validés cliniquement.
      </p>
    </div>
    <div>
      <h4>Réseau</h4>
      <ul>
        <li><a href="/pool">Pool de minage (PPLNS / SOLO)</a></li>
        <li><a href="/blocks">Blocs minés</a></li>
        <li><a href="/explorer">Explorateur blockchain</a></li>
        <li><a href="/wallet">Web Wallet non-custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Portail scientifique</a></li>
        <li><a href="/api/discoveries.csv">Export découvertes (CSV)</a></li>
        <li><a href="/api/certified.sdf">Poses 3D Vina (Multi-SDF)</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR (JSON)</a></li>
      </ul>
    </div>
    <div>
      <h4>Développeurs &amp; Communauté</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub (Open-Source)</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord officiel</a></li>
        <li><a href="/api/info">API publique (/api/info)</a></li>
        <li><a href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger le mineur Linux</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Protocol · MolHash-V2 (1.07B) · 100 % Fair-Launch (0 % préminage)</span>
    <span>Testnet actif · Transition Mainnet à 20 000 blocs ou 27 janv. 2027</span>
  </div>
</footer>
<script>
(function(){
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el=document.getElementById('chNetHeight');
    if(el && d && d.height!=null) el.textContent='Bloc #' + Number(d.height).toLocaleString();
  }).catch(()=>{});
})();
function chCopy(text, btn){
  if(!navigator.clipboard) return;
  navigator.clipboard.writeText(text).then(()=>{
    if(btn){ const old=btn.textContent; btn.textContent='Copié !'; setTimeout(()=>btn.textContent=old, 1400); }
  });
}
function chFmtHash(h){
  h = Number(h||0);
  if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
  if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
  if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
  return Math.round(h)+' mol/s';
}
function chShort(s, a=10, b=6){
  if(!s) return '—';
  s = String(s);
  return s.length > a+b+3 ? s.slice(0,a)+'…'+s.slice(-b) : s;
}
function chAgo(ts){
  if(!ts) return '—';
  const sec = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
  if(sec < 60) return sec+' s';
  if(sec < 3600) return Math.floor(sec/60)+' min';
  if(sec < 86400) return Math.floor(sec/3600)+' h';
  return Math.floor(sec/86400)+' j';
}
</script>
<script src="/i18n.js"></script>
<script>
const params = new URLSearchParams(location.search);
let curAddr = (params.get('addr')||'').trim();
document.getElementById('mAddrInput').value = curAddr;
document.getElementById('mAddrLabel').textContent = curAddr || 'Aucune adresse sélectionnée';

function goMiner(){
  const a = (document.getElementById('mAddrInput').value||'').trim();
  if(a) location.href = '/miner?addr=' + encodeURIComponent(a);
}

async function loadMiner(){
  if(!curAddr) return;
  try {
    const [d, tn] = await Promise.all([
      fetch('/api/pool/miner/' + encodeURIComponent(curAddr)).then(r=>r.json()),
      fetch('/api/testnet/rewards').then(r=>r.json()).catch(()=>({participants:[]})),
    ]);
    document.getElementById('mBal').textContent = d.confirmed_balance || '0 CURA';
    const part = (tn.participants||[]).find(p=>p.address===curAddr);
    document.getElementById('mTnEst').textContent = part ? Number(part.est_mainnet_cura||0).toFixed(1)+' CURA' : '0 CURA';
    document.getElementById('mTnPct').textContent = part ? Number(part.share_pct||0).toFixed(2)+' % du Testnet' : 'Prorata 210 000 CURA';

    const ws = d.workers || [];
    const totalHr = ws.reduce((s,w)=>s+Number(w.est_hashrate_lps||w.reported_hashrate_lps||0),0);
    document.getElementById('mHash').textContent = chFmtHash(totalHr);
    document.getElementById('mWCount').textContent = ws.length + ' worker(s)';
    const pplnsPct = Number(d.pplns_share_pct ?? d.window_share_pct ?? 0);
    const hasSolo = ws.some(w=>(w.mode||'').toLowerCase()==='solo');
    document.getElementById('mShare').textContent = pplnsPct > 0 ? pplnsPct.toFixed(2)+' %' : (hasSolo ? 'SOLO Direct' : '0 %');
    const bestAff = ws.reduce((m,w)=> (w.best_affinity_mkcal && w.best_affinity_mkcal < m) ? w.best_affinity_mkcal : m, 0);
    document.getElementById('mBestAff').textContent = bestAff < 0 ? (bestAff/1000).toFixed(3)+' kcal/mol' : '—';

    const now = Date.now()/1000;
    document.getElementById('mWorkers').innerHTML = ws.map(w=>{
      const act = w.last_seen && (now - w.last_seen) < 300;
      const isSolo = (w.mode||'').toLowerCase()==='solo';
      return `<tr>
        <td>${act?'<span class="ch-badge ch-badge-green">Actif</span>':'<span class="ch-badge">Inactif</span>'}</td>
        <td><strong>${w.worker||'worker'}</strong></td>
        <td>${isSolo?'<span class="ch-badge ch-badge-amber">SOLO</span>':'<span class="ch-badge ch-badge-cyan">PPLNS</span>'}</td>
        <td class="mono c-cyan">${chFmtHash(w.est_hashrate_lps||w.reported_hashrate_lps||0)}</td>
        <td class="mono"><span class="c-green">${Number(w.shares_accepted||0).toLocaleString()}</span> / <span class="${(w.shares_rejected||0)>0?'c-red':'muted'}">${Number(w.shares_rejected||0)}</span></td>
        <td class="mono">${isSolo?'Réseau (SOLO)':Number(w.current_share_diff||64).toLocaleString()}</td>
        <td class="mono c-purple">${w.best_affinity_mkcal?(Number(w.best_affinity_mkcal)/1000).toFixed(3)+' kcal/mol':'—'}</td>
        <td class="muted">${chAgo(w.last_seen)}</td>
      </tr>`;
    }).join('') || '<tr><td colspan="8" class="muted">Aucun worker actif pour cette adresse.</td></tr>';

    const pays = d.recent_payouts || d.payouts || [];
    document.getElementById('mPays').innerHTML = pays.slice(0,25).map(p=>{
      const amt = p.amount_cura!=null ? Number(p.amount_cura).toFixed(4)+' tCURA' : (p.amount!=null ? (Number(p.amount)/1e8).toFixed(4)+' tCURA' : '—');
      const dt = p.timestamp ? new Date(p.timestamp*1000).toLocaleString() : '—';
      return `<tr class="clickable" onclick="location.href='/blocks?h=${p.height||p.block_height||0}'">
        <td class="mono"><strong>#${p.height||p.block_height||'—'}</strong></td>
        <td><span class="ch-badge ch-badge-teal">Coinbase</span></td>
        <td class="mono c-green">+${amt}</td>
        <td class="muted">${dt}</td>
      </tr>`;
    }).join('') || '<tr><td colspan="4" class="muted">Aucun paiement récent enregistré.</td></tr>';
  } catch(e) { console.error(e); }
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

const SITE_HTML: &str = r###"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" type="image/svg+xml" href="/logo.svg">
<title>CuraHash — Proof-of-Useful-Work Blockchain for Molecular Discovery</title>
<link rel="stylesheet" href="/theme.css">
<style>
.hero {
  position: relative; overflow: hidden;
  border-bottom: 1px solid var(--border);
  background: radial-gradient(900px 420px at 78% 20%, rgba(34,211,238,.09), transparent 65%),
              radial-gradient(650px 380px at 15% 10%, rgba(167,139,250,.07), transparent 60%),
              var(--bg);
}
.hero-inner {
  max-width: 1280px; margin: 0 auto; padding: 56px 24px 48px;
  display: grid; grid-template-columns: 1.15fr .85fr; gap: 36px; align-items: center;
}
.hero h1 {
  margin: 14px 0 16px; font-size: clamp(30px, 4.2vw, 48px); font-weight: 800;
  line-height: 1.1; letter-spacing: -.03em; color: var(--text);
}
.hero p.lead {
  margin: 0 0 26px; font-size: 16px; line-height: 1.65; color: var(--muted); max-width: 560px;
}
.hero-cta { display: flex; gap: 12px; flex-wrap: wrap; }
.hero-canvas-box {
  background: var(--bg-2); border: 1px solid var(--border); border-radius: var(--radius);
  padding: 14px; position: relative;
}
.hero-canvas-box canvas { width: 100%; height: 290px; display: block; border-radius: 8px; }
.hero-canvas-meta {
  display: flex; justify-content: space-between; align-items: center; margin-top: 10px;
  font-size: 11.5px; color: var(--muted);
}
.pillar-icon {
  width: 36px; height: 36px; border-radius: 9px; display: grid; place-items: center;
  margin-bottom: 12px; font-weight: 700; font-size: 15px;
}
@media (max-width: 960px) {
  .hero-inner { grid-template-columns: 1fr; padding: 36px 16px 32px; }
  .hero-canvas-box canvas { height: 220px; }
}
</style>
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-tag">Testnet</span>
    </a>
    <div class="ch-links">
      <a href="/" class="active">Accueil</a>
      <a href="/pool" class="">Minage</a>
      <a href="/blocks" class="">Blocs</a>
      <a href="/explorer" class="">Explorateur</a>
      <a href="/science" class="">Science</a>
      <a href="/wallet" class="">Wallet</a>
      <a href="https://github.com/Curahash/curahash#readme" target="_blank" rel="noopener">Docs</a>
    </div>
    <div class="ch-nav-right">
      <span class="ch-net-pill" id="chNetPill" title="État du réseau CuraHash"><span class="ch-dot"></span><span id="chNetHeight">En ligne</span></span>
      <a class="ch-btn ch-btn-primary ch-btn-sm" href="/pool">Commencer à miner</a>
    </div>
  </nav>
</header>

<section class="hero">
  <div class="hero-inner">
    <div>
      <span class="ch-badge ch-badge-cyan">Proof-of-Useful-Work · MolHash-V2 (1.07B) · Testnet Actif</span>
      <h1>Transforming Computing Power Into Scientific Discovery.</h1>
      <p class="lead">CuraHash transforme la puissance de calcul décentralisée en recherche moléculaire utile, grâce à une blockchain Proof-of-Useful-Work déterministe et ouverte.</p>
      <div class="hero-cta">
        <a class="ch-btn ch-btn-primary" href="/pool">Commencer à miner →</a>
        <a class="ch-btn" href="/explorer">Explorer la blockchain</a>
        <a class="ch-btn ch-btn-teal" href="/science">Portail scientifique</a>
      </div>
    </div>
    <div class="hero-canvas-box">
      <canvas id="molCanvas"></canvas>
      <div class="hero-canvas-meta">
        <span><span class="c-cyan">●</span> Criblage déterministe · 10 cibles PDB</span>
        <span class="mono" id="heroLiveMeta">AutoDock Vina 1.2.7</span>
      </div>
    </div>
  </div>
</section>

<main class="wrap">
  <!-- Live Network Stats Band -->
  <div class="ch-section-head">
    <h2>Statistiques réseau en direct</h2>
    <span class="small muted" id="homeUpdated">Actualisation en cours…</span>
  </div>
  <div class="ch-kpi-grid ch-kpi-grid-7">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hashrate global</div><div class="ch-kpi-val c-cyan" id="hHash">—</div><div class="ch-kpi-sub">Réseau P2P</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs minés</div><div class="ch-kpi-val" id="hBlocks">—</div><div class="ch-kpi-sub" id="hBlkSplit">PPLNS / SOLO</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Mineurs actifs</div><div class="ch-kpi-val c-green" id="hMiners">—</div><div class="ch-kpi-sub">Adresses uniques</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Workers actifs</div><div class="ch-kpi-val" id="hWorkers">—</div><div class="ch-kpi-sub">GPU / CPU</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hauteur chaîne</div><div class="ch-kpi-val" id="hHeight">—</div><div class="ch-kpi-sub">LWMA ~60 s</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Difficulté réseau</div><div class="ch-kpi-val" id="hDiff">—</div><div class="ch-kpi-sub">Cible dynamique</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Cibles moléculaires</div><div class="ch-kpi-val c-purple" id="hTargets">10</div><div class="ch-kpi-sub" id="hCertSub">Certifiées Vina</div></div>
  </div>

  <!-- Why CuraHash -->
  <div class="ch-section-head">
    <h2>Pourquoi CuraHash ?</h2>
    <span class="small muted">Infrastructure ouverte, reproductible et sans préminage</span>
  </div>
  <div class="ch-grid-3">
    <div class="ch-card">
      <div class="pillar-icon" style="background:rgba(34,211,238,.12);color:var(--cyan);border:1px solid rgba(34,211,238,.28)">01</div>
      <h3 class="ch-card-title" style="margin-bottom:8px">Useful Proof of Work</h3>
      <p class="muted" style="margin:0">Chaque bloc validé exécute un criblage moléculaire déterministe bit-à-bit (`MolHash-V2`) sur 10 cibles protéiques PDB d'intérêt thérapeutique.</p>
    </div>
    <div class="ch-card">
      <div class="pillar-icon" style="background:rgba(34,197,94,.12);color:var(--green);border:1px solid rgba(34,197,94,.28)">02</div>
      <h3 class="ch-card-title" style="margin-bottom:8px">Decentralized Mining</h3>
      <p class="muted" style="margin:0">Chaque nœud complet `cura-node` est une pool autonome PPLNS &amp; SOLO. Zéro préminage, 100 % Fair-Launch, récompenses transparentes on-chain.</p>
    </div>
    <div class="ch-card">
      <div class="pillar-icon" style="background:rgba(167,139,250,.12);color:var(--purple);border:1px solid rgba(167,139,250,.28)">03</div>
      <h3 class="ch-card-title" style="margin-bottom:8px">Open Scientific Data</h3>
      <p class="muted" style="margin:0">Les candidats retenus sont recertifiés en 3D par AutoDock Vina 1.2.7 + RDKit (PAINS, Brenk, Lipinski, Veber) et exportables en `.SDF`, `.CSV` et FAIR `.JSON`.</p>
    </div>
  </div>

  <!-- Live Network Activity -->
  <div class="ch-section-head">
    <h2>Activité réseau en direct</h2>
    <a class="ch-btn ch-btn-sm" href="/explorer">Ouvrir l'explorateur →</a>
  </div>
  <div class="ch-grid-2">
    <div class="ch-card">
      <div class="ch-card-head">
        <h3 class="ch-card-title">Derniers blocs validés</h3>
        <a class="small" href="/blocks">Tous les blocs →</a>
      </div>
      <div class="ch-table-wrap">
        <table class="ch-table">
          <thead><tr><th>Hauteur</th><th>Mode</th><th>Cible</th><th>Affinité</th><th>Âge</th></tr></thead>
          <tbody id="homeBlocks"><tr><td colspan="5" class="muted">Chargement…</td></tr></tbody>
        </table>
      </div>
    </div>
    <div class="ch-card">
      <div class="ch-card-head">
        <h3 class="ch-card-title">Dernières molécules certifiées Vina 1.2.7</h3>
        <a class="small" href="/science">Catalogue complet →</a>
      </div>
      <div class="ch-table-wrap">
        <table class="ch-table">
          <thead><tr><th>Famille</th><th>Cible PDB</th><th>Vina (kcal/mol)</th><th>Statut</th></tr></thead>
          <tbody id="homeMols"><tr><td colspan="4" class="muted">Chargement…</td></tr></tbody>
        </table>
      </div>
    </div>
  </div>

  <!-- Mining & Science Highlights -->
  <div class="ch-grid-2" style="margin-top:20px">
    <div class="ch-card">
      <div class="ch-card-head">
        <h3 class="ch-card-title">Minage GPU / CPU ouvert</h3>
        <span class="ch-badge ch-badge-green">10 CURA / bloc</span>
      </div>
      <p class="muted" style="margin:0 0 14px">Mine directement en <strong>PPLNS</strong> (fenêtre 500 shares, frais 2 % vers le Pot de Listing public) ou en <strong>SOLO</strong> (100 % du bloc). Compatible GPU NVIDIA CUDA et CPU multi-cœurs.</p>
      <div style="display:flex;gap:10px;flex-wrap:wrap">
        <a class="ch-btn ch-btn-primary" href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger le mineur Linux</a>
        <a class="ch-btn" href="/pool">Tableau de bord Minage</a>
      </div>
    </div>
    <div class="ch-card">
      <div class="ch-card-head">
        <h3 class="ch-card-title">Plateforme scientifique ouverte</h3>
        <span class="ch-badge ch-badge-purple">FAIR · In Silico</span>
      </div>
      <p class="muted" style="margin:0 0 14px">Accès libre aux 10 cibles PDB, poses 3D `.SDF`, filtres médicinaux et exports CSV/JSON pour les laboratoires. <em>Les résultats informatiques in silico ne constituent pas des médicaments validés cliniquement.</em></p>
      <div style="display:flex;gap:10px;flex-wrap:wrap">
        <a class="ch-btn ch-btn-teal" href="/science">Explorer les résultats</a>
        <a class="ch-btn" href="/api/certified/bundle.json">Bundle FAIR JSON</a>
      </div>
    </div>
  </div>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <a class="ch-brand" href="/" style="margin-bottom:10px">
        <img src="/logo.svg" alt="CuraHash"><span>CuraHash</span>
      </a>
      <p class="muted small" style="max-width:320px;margin:8px 0 0">
        Blockchain Proof-of-Useful-Work dédiée au criblage moléculaire déterministe (MolHash-V2 · 10 cibles PDB · certification AutoDock Vina 1.2.7). Les candidats calculés <em>in silico</em> ne constituent pas des médicaments validés cliniquement.
      </p>
    </div>
    <div>
      <h4>Réseau</h4>
      <ul>
        <li><a href="/pool">Pool de minage (PPLNS / SOLO)</a></li>
        <li><a href="/blocks">Blocs minés</a></li>
        <li><a href="/explorer">Explorateur blockchain</a></li>
        <li><a href="/wallet">Web Wallet non-custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Portail scientifique</a></li>
        <li><a href="/api/discoveries.csv">Export découvertes (CSV)</a></li>
        <li><a href="/api/certified.sdf">Poses 3D Vina (Multi-SDF)</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR (JSON)</a></li>
      </ul>
    </div>
    <div>
      <h4>Développeurs &amp; Communauté</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub (Open-Source)</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord officiel</a></li>
        <li><a href="/api/info">API publique (/api/info)</a></li>
        <li><a href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger le mineur Linux</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Protocol · MolHash-V2 (1.07B) · 100 % Fair-Launch (0 % préminage)</span>
    <span>Testnet actif · Transition Mainnet à 20 000 blocs ou 27 janv. 2027</span>
  </div>
</footer>
<script>
(function(){
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el=document.getElementById('chNetHeight');
    if(el && d && d.height!=null) el.textContent='Bloc #' + Number(d.height).toLocaleString();
  }).catch(()=>{});
})();
function chCopy(text, btn){
  if(!navigator.clipboard) return;
  navigator.clipboard.writeText(text).then(()=>{
    if(btn){ const old=btn.textContent; btn.textContent='Copié !'; setTimeout(()=>btn.textContent=old, 1400); }
  });
}
function chFmtHash(h){
  h = Number(h||0);
  if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
  if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
  if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
  return Math.round(h)+' mol/s';
}
function chShort(s, a=10, b=6){
  if(!s) return '—';
  s = String(s);
  return s.length > a+b+3 ? s.slice(0,a)+'…'+s.slice(-b) : s;
}
function chAgo(ts){
  if(!ts) return '—';
  const sec = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
  if(sec < 60) return sec+' s';
  if(sec < 3600) return Math.floor(sec/60)+' min';
  if(sec < 86400) return Math.floor(sec/3600)+' h';
  return Math.floor(sec/86400)+' j';
}
</script>
<script src="/i18n.js"></script>
<script>
// Lightweight subtle molecular network canvas (pauses when tab hidden)
(function(){
  const cv = document.getElementById('molCanvas');
  if(!cv) return;
  const ctx = cv.getContext('2d');
  let W=0, H=0;
  function resize(){
    const r = cv.getBoundingClientRect();
    W = cv.width = Math.max(300, Math.floor(r.width * (window.devicePixelRatio||1)));
    H = cv.height = Math.max(200, Math.floor(r.height * (window.devicePixelRatio||1)));
  }
  resize(); window.addEventListener('resize', resize);
  const N = 26, pts = [];
  const colors = ['#22D3EE','#14B8A6','#A78BFA','#22C55E'];
  for(let i=0;i<N;i++){
    pts.push({
      x: Math.random(), y: Math.random(),
      vx: (Math.random()-.5)*0.0007, vy: (Math.random()-.5)*0.0007,
      r: 2.5 + Math.random()*3.2, c: colors[i % colors.length]
    });
  }
  function frame(){
    if(!document.hidden){
      ctx.clearRect(0,0,W,H);
      for(let i=0;i<N;i++){
        const p=pts[i]; p.x+=p.vx; p.y+=p.vy;
        if(p.x<0.05||p.x>0.95) p.vx*=-1;
        if(p.y<0.08||p.y>0.92) p.vy*=-1;
      }
      ctx.lineWidth = 1 * (window.devicePixelRatio||1);
      for(let i=0;i<N;i++){
        for(let j=i+1;j<N;j++){
          const dx=(pts[i].x-pts[j].x)*W, dy=(pts[i].y-pts[j].y)*H;
          const d=Math.hypot(dx,dy);
          if(d < W*0.22){
            ctx.strokeStyle = 'rgba(34,211,238,' + (0.22*(1 - d/(W*0.22))).toFixed(3) + ')';
            ctx.beginPath(); ctx.moveTo(pts[i].x*W, pts[i].y*H); ctx.lineTo(pts[j].x*W, pts[j].y*H); ctx.stroke();
          }
        }
      }
      for(let i=0;i<N;i++){
        const p=pts[i];
        ctx.fillStyle = p.c;
        ctx.beginPath(); ctx.arc(p.x*W, p.y*H, p.r*(window.devicePixelRatio||1), 0, Math.PI*2); ctx.fill();
      }
    }
    requestAnimationFrame(frame);
  }
  requestAnimationFrame(frame);
})();

async function loadHome(){
  try {
    const [info, net, blks, cert] = await Promise.all([
      fetch('/api/info').then(r=>r.json()),
      fetch('/api/network/stats').then(r=>r.json()).catch(()=>({})),
      fetch('/api/blocks').then(r=>r.json()),
      fetch('/api/certified').then(r=>r.json()).catch(()=>({molecules:[]})),
    ]);
    document.getElementById('hHash').textContent = chFmtHash(net.total_hashrate_lps || (info.network&&info.network.total_hashrate_lps) || 0);
    document.getElementById('hBlocks').textContent = Number(blks.total_blocks ?? info.height ?? 0).toLocaleString();
    document.getElementById('hBlkSplit').textContent = (blks.total_pplns??0)+' PPLNS · '+(blks.total_solo??0)+' SOLO';
    document.getElementById('hMiners').textContent = Number(net.total_miners ?? 0).toLocaleString();
    document.getElementById('hWorkers').textContent = Number(net.total_workers ?? 0).toLocaleString();
    document.getElementById('hHeight').textContent = '#'+Number(info.height ?? 0).toLocaleString();
    document.getElementById('hDiff').textContent = Number(info.difficulty ?? 0).toLocaleString();
    document.getElementById('hTargets').textContent = String(info.campaigns ?? 10);
    const lc = cert.lab_certified ?? 0, totC = cert.count ?? (cert.molecules||[]).length;
    document.getElementById('hCertSub').textContent = lc + ' certifiées / ' + totC;
    document.getElementById('heroLiveMeta').textContent = lc + ' hits Vina 1.2.7 certifiés';
    document.getElementById('homeUpdated').textContent = 'Mis à jour · ' + new Date().toLocaleTimeString();

    const bRows = (blks.blocks||[]).slice(0,6).map(b=>{
      const isPplns = Number(b.payouts||1) > 1;
      const badge = isPplns ? '<span class="ch-badge ch-badge-cyan">PPLNS</span>' : '<span class="ch-badge ch-badge-amber">SOLO</span>';
      return `<tr class="clickable" onclick="location.href='/blocks?h=${b.height}'">
        <td class="mono"><strong>#${b.height}</strong></td>
        <td>${badge}</td>
        <td class="mono">${b.target_id||'—'}</td>
        <td class="c-purple mono">${b.affinity_kcal!=null?Number(b.affinity_kcal).toFixed(2)+' kcal/mol':'—'}</td>
        <td class="muted">${chAgo(b.timestamp)}</td>
      </tr>`;
    }).join('');
    document.getElementById('homeBlocks').innerHTML = bRows || '<tr><td colspan="5" class="muted">Aucun bloc</td></tr>';

    const mRows = (cert.molecules||[]).slice(0,6).map(m=>{
      const st = m.lab_certified ? '<span class="ch-badge ch-badge-green">Certifiée</span>' : '<span class="ch-badge">Analysée</span>';
      return `<tr class="clickable" onclick="location.href='/science'">
        <td><strong>${m.scaffold||m.family||chShort(m.ligand_hash,8,4)}</strong></td>
        <td class="mono">${m.pdb||m.target_id||'—'}</td>
        <td class="c-teal mono">${m.vina_kcal!=null?Number(m.vina_kcal).toFixed(2):'—'}</td>
        <td>${st}</td>
      </tr>`;
    }).join('');
    document.getElementById('homeMols').innerHTML = mRows || '<tr><td colspan="4" class="muted">Certification en cours…</td></tr>';
  } catch(e) { console.error(e); }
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
<title>Pool de Minage (PPLNS &amp; SOLO) — CuraHash</title>
<link rel="stylesheet" href="/theme.css">
<style>
.chart-box { position: relative; height: 220px; width: 100%; background: var(--bg-2); border: 1px solid var(--border); border-radius: var(--radius-sm); padding: 10px; }
.chart-box svg { width: 100%; height: 100%; display: block; }
.strip-bar {
  display: grid; grid-template-columns: 1.2fr 1fr; gap: 14px; margin-top: 14px;
}
@media (max-width: 900px) { .strip-bar { grid-template-columns: 1fr; } }
</style>
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-tag">Testnet</span>
    </a>
    <div class="ch-links">
      <a href="/" class="">Accueil</a>
      <a href="/pool" class="active">Minage</a>
      <a href="/blocks" class="">Blocs</a>
      <a href="/explorer" class="">Explorateur</a>
      <a href="/science" class="">Science</a>
      <a href="/wallet" class="">Wallet</a>
      <a href="https://github.com/Curahash/curahash#readme" target="_blank" rel="noopener">Docs</a>
    </div>
    <div class="ch-nav-right">
      <span class="ch-net-pill" id="chNetPill" title="État du réseau CuraHash"><span class="ch-dot"></span><span id="chNetHeight">En ligne</span></span>
      <a class="ch-btn ch-btn-primary ch-btn-sm" href="/pool">Commencer à miner</a>
    </div>
  </nav>
</header>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <h1>Tableau de Bord Minage — Pool CuraHash</h1>
      <p>Nœud-pool autonome · PPLNS (`2 %` Pot de Listing) &amp; SOLO (`100 %` bloc) · MolHash-V2 (1.07B)</p>
    </div>
    <div style="display:flex;gap:8px;flex-wrap:wrap">
      <span class="ch-badge ch-badge-green" id="pStatusBadge">Pool active</span>
      <span class="ch-badge ch-badge-cyan" id="pUpdated">—</span>
    </div>
  </div>

  <!-- Compact 8-tile Global Dashboard -->
  <div class="ch-kpi-grid">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hashrate Réseau</div><div class="ch-kpi-val c-cyan" id="pNetHash">—</div><div class="ch-kpi-sub" id="pNodesSub">— nœuds</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hashrate Pool</div><div class="ch-kpi-val c-teal" id="pPoolHash">—</div><div class="ch-kpi-sub" id="pValidSub">Validité —</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Mineurs &amp; Workers</div><div class="ch-kpi-val c-green" id="pWorkers">—</div><div class="ch-kpi-sub" id="pMinersSub">— mineurs</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Difficulté &amp; Temps bloc</div><div class="ch-kpi-val" id="pDiff">—</div><div class="ch-kpi-sub" id="pAvgTime">Moy. —</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hauteur &amp; Récompense</div><div class="ch-kpi-val" id="pHeight">—</div><div class="ch-kpi-sub">10,00 tCURA / bloc</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs PPLNS</div><div class="ch-kpi-val c-cyan" id="blkPplnsCnt">—</div><div class="ch-kpi-sub" id="blkPplnsLast">Dernier : —</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs SOLO</div><div class="ch-kpi-val c-amber" id="blkSoloCnt">—</div><div class="ch-kpi-sub" id="blkSoloLast">Dernier : —</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Pot de Listing (2 %)</div><div class="ch-kpi-val c-purple" id="pTreasury">—</div><div class="ch-kpi-sub"><a href="/explorer" class="small">Audit on-chain</a></div></div>
  </div>

  <!-- Compact Personal Miner Search (opens dedicated /miner?addr=...) -->
  <section class="ch-card" style="margin-top:14px;border-color:rgba(34,211,238,.35);padding:15px 18px">
    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:8px;margin-bottom:9px">
      <div style="display:flex;align-items:center;gap:8px">
        <strong style="font-size:14.5px">Mon Tableau de Bord Mineur</strong>
        <span class="ch-badge ch-badge-cyan">Page dédiée</span>
      </div>
      <span class="small muted">Entre ton adresse <span class="mono">cura1…</span> pour ouvrir ta page personnelle (solde, part Testnet, workers, paiements)</span>
    </div>
    <div class="ch-search-row">
      <input class="ch-input mono" type="text" id="addrLookup" placeholder="Colle ton adresse cura1... et appuie sur Entrée" onkeydown="if(event.key==='Enter')openMinerPage()">
      <button class="ch-btn ch-btn-primary" type="button" onclick="openMinerPage()">Ouvrir mes stats →</button>
    </div>
  </section>

  <!-- Compact Testnet -> Mainnet Progress Strip -->
  <section class="ch-card" style="margin-top:14px;padding:14px 18px">
    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:8px;margin-bottom:8px">
      <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
        <strong>Transition Testnet → Mainnet</strong>
        <span class="ch-badge ch-badge-teal">1 % Mainnet (210 000 CURA) au prorata</span>
      </div>
      <span class="small mono muted" id="tnProgressTxt">#0 / 20 000 blocs · 27 janv. 2027 · snapshot annoncé 72 h avant</span>
    </div>
    <div class="ch-progress"><div class="ch-progress-fill" id="tnBar" style="width:1%"></div></div>
  </section>

  <!-- Interactive Multi-Timeframe Hashrate & Blocks Chart -->
  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head">
      <div>
        <h2 class="ch-card-title">Performance &amp; Évolution du Réseau (données réelles)</h2>
        <span class="small muted" id="chartSub">Difficulté &amp; hashrate estimé des derniers blocs</span>
      </div>
      <div class="ch-tabs" id="tfTabs">
        <button class="ch-tab active" data-tf="1h" onclick="setTf('1h',this)">1H</button>
        <button class="ch-tab" data-tf="24h" onclick="setTf('24h',this)">24H</button>
        <button class="ch-tab" data-tf="7d" onclick="setTf('7d',this)">7J</button>
        <button class="ch-tab" data-tf="30d" onclick="setTf('30d',this)">30J</button>
      </div>
    </div>
    <div class="chart-box" id="chartBox"></div>
  </section>

  <!-- 2 Pro Mining Method Cards: PPLNS vs SOLO -->
  <div class="ch-grid-2" style="margin-top:16px">
    <div class="ch-card" style="border-color:rgba(34,211,238,.3)">
      <div class="ch-card-head">
        <h3 class="ch-card-title">Mode PPLNS <span class="ch-badge ch-badge-cyan">Partagé</span></h3>
        <span class="small muted">Frais 2 % (Pot de Listing)</span>
      </div>
      <p class="muted" style="margin:0 0 12px">Paiement proportionnel aux <strong>500 derniers shares</strong> (VarDiff automatique). Lisse la variance sur chaque bloc PPLNS trouvé par la pool.</p>
      <div class="ch-kv-grid" style="margin-bottom:14px">
        <div class="k">Fenêtre PPLNS</div><div class="v mono">500 shares</div>
        <div class="k">Blocs PPLNS trouvés</div><div class="v mono c-cyan" id="cardPplnsBlks">—</div>
        <div class="k">Part distribuée</div><div class="v mono">9,80 tCURA / bloc</div>
      </div>
      <a class="ch-btn ch-btn-primary ch-btn-sm" href="#setup">Miner en PPLNS ↓</a>
    </div>
    <div class="ch-card" style="border-color:rgba(245,158,11,.3)">
      <div class="ch-card-head">
        <h3 class="ch-card-title">Mode SOLO <span class="ch-badge ch-badge-amber">Direct</span></h3>
        <span class="small muted">100 % du bloc au découvreur</span>
      </div>
      <p class="muted" style="margin:0 0 12px">Tu mines directement contre la <strong>difficulté réseau complète</strong>. Si ton rig trouve le bloc, tu reçois l'intégralité de la récompense (sans garantie de fréquence).</p>
      <div class="ch-kv-grid" style="margin-bottom:14px">
        <div class="k">Difficulté cible</div><div class="v mono">Réseau (SOLO)</div>
        <div class="k">Blocs SOLO trouvés</div><div class="v mono c-amber" id="cardSoloBlks">—</div>
        <div class="k">Récompense bloc</div><div class="v mono">10,00 tCURA</div>
      </div>
      <a class="ch-btn ch-btn-sm" href="#setup">Miner en SOLO ↓</a>
    </div>
  </div>

  <!-- Miners Leaderboard & Workers Table -->
  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head">
      <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
        <h2 class="ch-card-title">Workers &amp; Mineurs Connectés</h2>
        <div class="ch-tabs" id="modeTabs">
          <button class="ch-tab active" onclick="setModeFilter('all',this)">Tous</button>
          <button class="ch-tab" onclick="setModeFilter('pplns',this)">PPLNS</button>
          <button class="ch-tab" onclick="setModeFilter('solo',this)">SOLO</button>
        </div>
      </div>
      <input class="ch-input" style="max-width:260px" id="wSearch" placeholder="Filtrer par worker ou adresse…" oninput="renderWorkers()">
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead>
          <tr>
            <th>Statut</th>
            <th class="sortable" onclick="sortWorkers('worker')">Worker</th>
            <th>Mode</th>
            <th class="sortable" onclick="sortWorkers('address')">Adresse</th>
            <th class="sortable" onclick="sortWorkers('hr')">Hashrate</th>
            <th class="sortable" onclick="sortWorkers('shares')">Shares OK / Rej</th>
            <th>Diff Share</th>
            <th class="sortable" onclick="sortWorkers('aff')">Meilleure Affinité</th>
            <th>Activité</th>
          </tr>
        </thead>
        <tbody id="workersBody"><tr><td colspan="9" class="muted">Chargement…</td></tr></tbody>
      </table>
    </div>
  </section>

  <!-- Miner Configuration & Launch Commands -->
  <section class="ch-card" id="setup" style="margin-top:16px">
    <div class="ch-card-head">
      <h2 class="ch-card-title">Configuration du Mineur</h2>
      <div style="display:flex;gap:8px;flex-wrap:wrap">
        <a class="ch-btn ch-btn-primary ch-btn-sm" href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger Linux x86_64</a>
        <a class="ch-btn ch-btn-sm" href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">Sources GitHub (Linux / Windows)</a>
      </div>
    </div>
    <div class="ch-kv-grid" style="margin-bottom:12px">
      <div class="k">URL Pool / Nœud</div><div class="v mono">https://curahash.be</div>
      <div class="k">Port P2P Nœud</div><div class="v mono">8350</div>
    </div>
    <div class="small muted" style="margin-top:8px">Lancer en <strong>PPLNS</strong> (GPU NVIDIA CUDA) :</div>
    <div class="ch-code-box" id="cmdPplns">./cura-miner --node https://curahash.be --address TON_ADRESSE_CURA1 --worker mon_rig --mode pplns --gpu<button class="ch-btn ch-btn-sm ch-copy-btn" onclick="chCopy(document.getElementById('cmdPplns').childNodes[0].textContent.trim(),this)">Copier</button></div>
    <div class="small muted" style="margin-top:10px">Lancer en <strong>SOLO</strong> (100 % du bloc) :</div>
    <div class="ch-code-box" id="cmdSolo">./cura-miner --node https://curahash.be --address TON_ADRESSE_CURA1 --worker mon_rig --mode solo --gpu<button class="ch-btn ch-btn-sm ch-copy-btn" onclick="chCopy(document.getElementById('cmdSolo').childNodes[0].textContent.trim(),this)">Copier</button></div>
  </section>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <a class="ch-brand" href="/" style="margin-bottom:10px">
        <img src="/logo.svg" alt="CuraHash"><span>CuraHash</span>
      </a>
      <p class="muted small" style="max-width:320px;margin:8px 0 0">
        Blockchain Proof-of-Useful-Work dédiée au criblage moléculaire déterministe (MolHash-V2 · 10 cibles PDB · certification AutoDock Vina 1.2.7). Les candidats calculés <em>in silico</em> ne constituent pas des médicaments validés cliniquement.
      </p>
    </div>
    <div>
      <h4>Réseau</h4>
      <ul>
        <li><a href="/pool">Pool de minage (PPLNS / SOLO)</a></li>
        <li><a href="/blocks">Blocs minés</a></li>
        <li><a href="/explorer">Explorateur blockchain</a></li>
        <li><a href="/wallet">Web Wallet non-custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Portail scientifique</a></li>
        <li><a href="/api/discoveries.csv">Export découvertes (CSV)</a></li>
        <li><a href="/api/certified.sdf">Poses 3D Vina (Multi-SDF)</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR (JSON)</a></li>
      </ul>
    </div>
    <div>
      <h4>Développeurs &amp; Communauté</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub (Open-Source)</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord officiel</a></li>
        <li><a href="/api/info">API publique (/api/info)</a></li>
        <li><a href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger le mineur Linux</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Protocol · MolHash-V2 (1.07B) · 100 % Fair-Launch (0 % préminage)</span>
    <span>Testnet actif · Transition Mainnet à 20 000 blocs ou 27 janv. 2027</span>
  </div>
</footer>
<script>
(function(){
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el=document.getElementById('chNetHeight');
    if(el && d && d.height!=null) el.textContent='Bloc #' + Number(d.height).toLocaleString();
  }).catch(()=>{});
})();
function chCopy(text, btn){
  if(!navigator.clipboard) return;
  navigator.clipboard.writeText(text).then(()=>{
    if(btn){ const old=btn.textContent; btn.textContent='Copié !'; setTimeout(()=>btn.textContent=old, 1400); }
  });
}
function chFmtHash(h){
  h = Number(h||0);
  if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
  if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
  if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
  return Math.round(h)+' mol/s';
}
function chShort(s, a=10, b=6){
  if(!s) return '—';
  s = String(s);
  return s.length > a+b+3 ? s.slice(0,a)+'…'+s.slice(-b) : s;
}
function chAgo(ts){
  if(!ts) return '—';
  const sec = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
  if(sec < 60) return sec+' s';
  if(sec < 3600) return Math.floor(sec/60)+' min';
  if(sec < 86400) return Math.floor(sec/3600)+' h';
  return Math.floor(sec/86400)+' j';
}
</script>
<script src="/i18n.js"></script>
<script>
let allWorkers = [], allBlocks = [], curTf = '1h', curMode = 'all', sortKey = 'hr', sortAsc = false;

function openMinerPage(){
  const v = (document.getElementById('addrLookup').value||'').trim();
  if(!v) return;
  location.href = '/miner?addr=' + encodeURIComponent(v);
}
function setTf(tf, btn){
  curTf = tf;
  document.querySelectorAll('#tfTabs .ch-tab').forEach(b=>b.classList.remove('active'));
  if(btn) btn.classList.add('active');
  renderChart();
}
function setModeFilter(m, btn){
  curMode = m;
  document.querySelectorAll('#modeTabs .ch-tab').forEach(b=>b.classList.remove('active'));
  if(btn) btn.classList.add('active');
  renderWorkers();
}
function sortWorkers(k){
  if(sortKey===k) sortAsc=!sortAsc; else { sortKey=k; sortAsc=(k==='worker'||k==='address'||k==='aff'); }
  renderWorkers();
}

function renderChart(){
  const box = document.getElementById('chartBox');
  const now = Date.now()/1000;
  const win = curTf==='1h'?3600 : curTf==='24h'?86400 : curTf==='7d'?604800 : 2592000;
  const pts = allBlocks.slice().reverse().filter(b=>!b.timestamp || (now - b.timestamp) <= win);
  if(pts.length < 2){
    box.innerHTML = '<div class="muted small" style="display:grid;place-items:center;height:100%">Données insuffisantes sur cette fenêtre ('+pts.length+' bloc).</div>';
    return;
  }
  const vals = pts.map(b=>Number(b.difficulty||0)/60.0);
  const mn = Math.min(...vals), mx = Math.max(...vals, mn+1);
  const W=800, H=180, P=14;
  const coords = vals.map((v,i)=>{
    const x = P + (i/(vals.length-1))*(W-2*P);
    const y = H-P - ((v-mn)/(mx-mn))*(H-2*P);
    return [x,y];
  });
  const line = coords.map((c,i)=>(i?'L':'M')+c[0].toFixed(1)+','+c[1].toFixed(1)).join(' ');
  const area = line + ` L${coords[coords.length-1][0].toFixed(1)},${H-P} L${coords[0][0].toFixed(1)},${H-P} Z`;
  document.getElementById('chartSub').textContent = `${pts.length} blocs réels · pic ${chFmtHash(mx)} · dernier #${pts[pts.length-1].height}`;
  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none">
    <defs><linearGradient id="cg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#22D3EE" stop-opacity=".28"/><stop offset="100%" stop-color="#22D3EE" stop-opacity="0"/></linearGradient></defs>
    <path d="${area}" fill="url(#cg)"/>
    <path d="${line}" fill="none" stroke="#22D3EE" stroke-width="2.2"/>
  </svg>`;
}

function renderWorkers(){
  const q = (document.getElementById('wSearch').value||'').trim().toLowerCase();
  const now = Date.now()/1000;
  let rows = allWorkers.filter(w=>{
    const m = (w.mode||'pplns').toLowerCase();
    if(curMode!=='all' && m!==curMode) return false;
    if(q && !String(w.worker||'').toLowerCase().includes(q) && !String(w.address||'').toLowerCase().includes(q)) return false;
    return true;
  });
  rows.sort((a,b)=>{
    let va, vb;
    if(sortKey==='hr'){ va=Number(a.est_hashrate_lps||a.reported_hashrate_lps||0); vb=Number(b.est_hashrate_lps||b.reported_hashrate_lps||0); }
    else if(sortKey==='shares'){ va=Number(a.shares_accepted||0); vb=Number(b.shares_accepted||0); }
    else if(sortKey==='aff'){ va=Number(a.best_affinity_mkcal||0); vb=Number(b.best_affinity_mkcal||0); }
    else if(sortKey==='address'){ va=String(a.address||''); vb=String(b.address||''); }
    else { va=String(a.worker||''); vb=String(b.worker||''); }
    return sortAsc ? (va>vb?1:-1) : (va<vb?1:-1);
  });
  document.getElementById('workersBody').innerHTML = rows.map(w=>{
    const active = w.last_seen && (now - w.last_seen) < 300;
    const st = active ? '<span class="ch-badge ch-badge-green">Actif</span>' : '<span class="ch-badge">Inactif</span>';
    const isSolo = (w.mode||'').toLowerCase()==='solo';
    const modeB = isSolo ? '<span class="ch-badge ch-badge-amber">SOLO</span>' : '<span class="ch-badge ch-badge-cyan">PPLNS</span>';
    const hr = chFmtHash(w.est_hashrate_lps || w.reported_hashrate_lps || 0);
    const diff = isSolo ? 'Réseau (SOLO)' : Number(w.current_share_diff||64).toLocaleString();
    const aff = w.best_affinity_mkcal ? (Number(w.best_affinity_mkcal)/1000).toFixed(3)+' kcal/mol' : '—';
    return `<tr>
      <td>${st}</td>
      <td><strong>${w.worker||'worker'}</strong></td>
      <td>${modeB}</td>
      <td class="mono"><a href="/miner?addr=${encodeURIComponent(w.address||'')}">${chShort(w.address,11,6)}</a></td>
      <td class="mono c-cyan">${hr}</td>
      <td class="mono"><span class="c-green">${Number(w.shares_accepted||0).toLocaleString()}</span> / <span class="${(w.shares_rejected||0)>0?'c-red':'muted'}">${Number(w.shares_rejected||0)}</span></td>
      <td class="mono">${diff}</td>
      <td class="mono c-purple">${aff}</td>
      <td class="muted">${chAgo(w.last_seen)}</td>
    </tr>`;
  }).join('') || '<tr><td colspan="9" class="muted">Aucun worker trouvé.</td></tr>';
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
    allWorkers = pw.workers || [];
    allBlocks = blks.blocks || [];
    const totalHr = net.total_hashrate_lps || ps.est_pool_hashrate_lps || 0;
    document.getElementById('pNetHash').textContent = chFmtHash(totalHr);
    document.getElementById('pNodesSub').textContent = (net.total_nodes||1)+' nœud(s) P2P';
    document.getElementById('pPoolHash').textContent = chFmtHash(ps.est_pool_hashrate_lps || totalHr);
    const acc = allWorkers.reduce((s,w)=>s+Number(w.shares_accepted||0),0);
    const rej = allWorkers.reduce((s,w)=>s+Number(w.shares_rejected||0),0);
    const valPct = (acc+rej)>0 ? (100*acc/(acc+rej)).toFixed(2)+' %' : '100 %';
    document.getElementById('pValidSub').textContent = 'Validité ' + valPct;
    const uniqM = new Set(allWorkers.map(w=>w.address)).size;
    document.getElementById('pWorkers').textContent = Number(ps.active_workers ?? allWorkers.length);
    document.getElementById('pMinersSub').textContent = (net.total_miners || uniqM) + ' mineurs actifs';
    document.getElementById('pDiff').textContent = Number(info.difficulty||0).toLocaleString();
    if(allBlocks.length >= 2){
      const dt = (allBlocks[0].timestamp - allBlocks[allBlocks.length-1].timestamp) / (allBlocks.length-1);
      document.getElementById('pAvgTime').textContent = 'Moy. ' + Math.max(1, Math.round(dt)) + ' s / bloc';
    }
    const h = Number(info.height||0);
    document.getElementById('pHeight').textContent = '#'+h.toLocaleString();
    document.getElementById('blkPplnsCnt').textContent = Number(blks.total_pplns??0).toLocaleString();
    document.getElementById('cardPplnsBlks').textContent = Number(blks.total_pplns??0).toLocaleString();
    document.getElementById('blkPplnsLast').textContent = blks.last_pplns ? 'Dernier : #'+blks.last_pplns.height : 'Dernier : —';
    document.getElementById('blkSoloCnt').textContent = Number(blks.total_solo??0).toLocaleString();
    document.getElementById('cardSoloBlks').textContent = Number(blks.total_solo??0).toLocaleString();
    document.getElementById('blkSoloLast').textContent = blks.last_solo ? 'Dernier : #'+blks.last_solo.height : 'Dernier : —';
    document.getElementById('pTreasury').textContent = Number(tr.balance_cura||0).toFixed(2) + ' tCURA';
    const pct = Math.min(100, Math.max(0.5, (h/20000)*100));
    document.getElementById('tnBar').style.width = pct.toFixed(2)+'%';
    document.getElementById('tnProgressTxt').textContent = `#${h.toLocaleString()} / 20 000 blocs (${pct.toFixed(2)} %) · 27 janv. 2027 · snapshot 72 h avant`;
    document.getElementById('pUpdated').textContent = 'Maj ' + new Date().toLocaleTimeString();
    renderWorkers();
    renderChart();
  } catch(e) { console.error(e); }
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
      <span class="ch-tag">Testnet</span>
    </a>
    <div class="ch-links">
      <a href="/" class="">Accueil</a>
      <a href="/pool" class="">Minage</a>
      <a href="/blocks" class="active">Blocs</a>
      <a href="/explorer" class="">Explorateur</a>
      <a href="/science" class="">Science</a>
      <a href="/wallet" class="">Wallet</a>
      <a href="https://github.com/Curahash/curahash#readme" target="_blank" rel="noopener">Docs</a>
    </div>
    <div class="ch-nav-right">
      <span class="ch-net-pill" id="chNetPill" title="État du réseau CuraHash"><span class="ch-dot"></span><span id="chNetHeight">En ligne</span></span>
      <a class="ch-btn ch-btn-primary ch-btn-sm" href="/pool">Commencer à miner</a>
    </div>
  </nav>
</header>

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
        <tbody id="bBody"><tr><td colspan="8" class="muted">Chargement…</td></tr></tbody>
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

<!-- Block Detail + Scientific Proof Modal -->
<div class="ch-modal-bg" id="blkModal" onclick="if(event.target===this)closeModal()">
  <div class="ch-modal">
    <div class="ch-card-head">
      <h2 class="ch-card-title" id="mTitle">Bloc #—</h2>
      <button class="ch-btn ch-btn-sm" onclick="closeModal()">Fermer ✕</button>
    </div>
    <div class="ch-kv-grid" id="mBlockKv"></div>
    <div style="margin-top:18px;padding-top:14px;border-top:1px solid var(--border)">
      <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:10px">
        <h3 class="ch-card-title c-purple">Scientific Proof (MolHash-V2)</h3>
        <a class="ch-btn ch-btn-teal ch-btn-sm" href="/api/discoveries.csv">Exporter CSV</a>
      </div>
      <div class="ch-kv-grid" id="mSciKv"></div>
    </div>
  </div>
</div>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <a class="ch-brand" href="/" style="margin-bottom:10px">
        <img src="/logo.svg" alt="CuraHash"><span>CuraHash</span>
      </a>
      <p class="muted small" style="max-width:320px;margin:8px 0 0">
        Blockchain Proof-of-Useful-Work dédiée au criblage moléculaire déterministe (MolHash-V2 · 10 cibles PDB · certification AutoDock Vina 1.2.7). Les candidats calculés <em>in silico</em> ne constituent pas des médicaments validés cliniquement.
      </p>
    </div>
    <div>
      <h4>Réseau</h4>
      <ul>
        <li><a href="/pool">Pool de minage (PPLNS / SOLO)</a></li>
        <li><a href="/blocks">Blocs minés</a></li>
        <li><a href="/explorer">Explorateur blockchain</a></li>
        <li><a href="/wallet">Web Wallet non-custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Portail scientifique</a></li>
        <li><a href="/api/discoveries.csv">Export découvertes (CSV)</a></li>
        <li><a href="/api/certified.sdf">Poses 3D Vina (Multi-SDF)</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR (JSON)</a></li>
      </ul>
    </div>
    <div>
      <h4>Développeurs &amp; Communauté</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub (Open-Source)</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord officiel</a></li>
        <li><a href="/api/info">API publique (/api/info)</a></li>
        <li><a href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger le mineur Linux</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Protocol · MolHash-V2 (1.07B) · 100 % Fair-Launch (0 % préminage)</span>
    <span>Testnet actif · Transition Mainnet à 20 000 blocs ou 27 janv. 2027</span>
  </div>
</footer>
<script>
(function(){
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el=document.getElementById('chNetHeight');
    if(el && d && d.height!=null) el.textContent='Bloc #' + Number(d.height).toLocaleString();
  }).catch(()=>{});
})();
function chCopy(text, btn){
  if(!navigator.clipboard) return;
  navigator.clipboard.writeText(text).then(()=>{
    if(btn){ const old=btn.textContent; btn.textContent='Copié !'; setTimeout(()=>btn.textContent=old, 1400); }
  });
}
function chFmtHash(h){
  h = Number(h||0);
  if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
  if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
  if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
  return Math.round(h)+' mol/s';
}
function chShort(s, a=10, b=6){
  if(!s) return '—';
  s = String(s);
  return s.length > a+b+3 ? s.slice(0,a)+'…'+s.slice(-b) : s;
}
function chAgo(ts){
  if(!ts) return '—';
  const sec = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
  if(sec < 60) return sec+' s';
  if(sec < 3600) return Math.floor(sec/60)+' min';
  if(sec < 86400) return Math.floor(sec/3600)+' h';
  return Math.floor(sec/86400)+' j';
}
</script>
<script src="/i18n.js"></script>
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
    document.getElementById('mSciKv').innerHTML = `
      <div class="k">Cible PDB</div><div class="v mono">${hdr.target_id || b.target_id || '—'}</div>
      <div class="k">Formule / Ligand</div><div class="v mono">${b.formula || hdr.ligand_hash || '—'}</div>
      <div class="k">Score d'affinité</div><div class="v mono c-purple"><strong>${aff}</strong></div>
      <div class="k">Nonce</div><div class="v mono">${hdr.nonce ?? b.nonce ?? '—'}</div>
      <div class="k">Algorithme</div><div class="v">MolHash-V2 (1.07B) · déterministe bit-à-bit</div>`;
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
  }).join('') || '<tr><td colspan="8" class="muted">Aucun bloc pour ce filtre.</td></tr>';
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
      <span class="ch-tag">Testnet</span>
    </a>
    <div class="ch-links">
      <a href="/" class="">Accueil</a>
      <a href="/pool" class="">Minage</a>
      <a href="/blocks" class="">Blocs</a>
      <a href="/explorer" class="active">Explorateur</a>
      <a href="/science" class="">Science</a>
      <a href="/wallet" class="">Wallet</a>
      <a href="https://github.com/Curahash/curahash#readme" target="_blank" rel="noopener">Docs</a>
    </div>
    <div class="ch-nav-right">
      <span class="ch-net-pill" id="chNetPill" title="État du réseau CuraHash"><span class="ch-dot"></span><span id="chNetHeight">En ligne</span></span>
      <a class="ch-btn ch-btn-primary ch-btn-sm" href="/pool">Commencer à miner</a>
    </div>
  </nav>
</header>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <h1>Explorateur Blockchain CuraHash</h1>
      <p>Recherche instantanée par adresse (<span class="mono">cura1…</span>), hash de transaction, hash de bloc ou numéro de bloc</p>
    </div>
  </div>

  <!-- Global Search Bar -->
  <section class="ch-card" style="border-color:rgba(34,211,238,.35);padding:16px 18px">
    <div class="ch-search-row">
      <input class="ch-input mono" id="exSearch" placeholder="Adresse cura1..., hash TX, hash de bloc ou hauteur (ex: 120)…" onkeydown="if(event.key==='Enter')runSearch()">
      <button class="ch-btn ch-btn-primary" onclick="runSearch()">Rechercher</button>
    </div>
  </section>

  <!-- Search Result Panel -->
  <section class="ch-card" id="exResult" style="display:none;margin-top:16px;border-color:var(--border-hi)"></section>

  <!-- Summary KPIs -->
  <div class="ch-kpi-grid" style="margin-top:16px">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Hauteur de Chaîne</div><div class="ch-kpi-val c-cyan" id="exHeight">—</div><div class="ch-kpi-sub">Blocs confirmés</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Difficulté Réseau</div><div class="ch-kpi-val" id="exDiff">—</div><div class="ch-kpi-sub">LWMA</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Mempool</div><div class="ch-kpi-val c-teal" id="exMempool">0</div><div class="ch-kpi-sub">En attente</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Pot de Listing (2 %)</div><div class="ch-kpi-val c-purple" id="exTreas">—</div><div class="ch-kpi-sub mono small">cura1k4v5…kmg3</div></div>
  </div>

  <!-- Recent Blocks & Transactions -->
  <div class="ch-grid-2" style="margin-top:16px">
    <section class="ch-card">
      <div class="ch-card-head">
        <h2 class="ch-card-title">Derniers Blocs</h2>
        <a class="small" href="/blocks">Vue complète →</a>
      </div>
      <div class="ch-table-wrap">
        <table class="ch-table">
          <thead><tr><th>Hauteur</th><th>Hash</th><th>Mode</th><th>Cible</th><th>Âge</th></tr></thead>
          <tbody id="exBlocks"><tr><td colspan="5" class="muted">Chargement…</td></tr></tbody>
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
          <tbody id="exTxs"><tr><td colspan="4" class="muted">Chargement…</td></tr></tbody>
        </table>
      </div>
    </section>
  </div>
</main>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <a class="ch-brand" href="/" style="margin-bottom:10px">
        <img src="/logo.svg" alt="CuraHash"><span>CuraHash</span>
      </a>
      <p class="muted small" style="max-width:320px;margin:8px 0 0">
        Blockchain Proof-of-Useful-Work dédiée au criblage moléculaire déterministe (MolHash-V2 · 10 cibles PDB · certification AutoDock Vina 1.2.7). Les candidats calculés <em>in silico</em> ne constituent pas des médicaments validés cliniquement.
      </p>
    </div>
    <div>
      <h4>Réseau</h4>
      <ul>
        <li><a href="/pool">Pool de minage (PPLNS / SOLO)</a></li>
        <li><a href="/blocks">Blocs minés</a></li>
        <li><a href="/explorer">Explorateur blockchain</a></li>
        <li><a href="/wallet">Web Wallet non-custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Portail scientifique</a></li>
        <li><a href="/api/discoveries.csv">Export découvertes (CSV)</a></li>
        <li><a href="/api/certified.sdf">Poses 3D Vina (Multi-SDF)</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR (JSON)</a></li>
      </ul>
    </div>
    <div>
      <h4>Développeurs &amp; Communauté</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub (Open-Source)</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord officiel</a></li>
        <li><a href="/api/info">API publique (/api/info)</a></li>
        <li><a href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger le mineur Linux</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Protocol · MolHash-V2 (1.07B) · 100 % Fair-Launch (0 % préminage)</span>
    <span>Testnet actif · Transition Mainnet à 20 000 blocs ou 27 janv. 2027</span>
  </div>
</footer>
<script>
(function(){
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el=document.getElementById('chNetHeight');
    if(el && d && d.height!=null) el.textContent='Bloc #' + Number(d.height).toLocaleString();
  }).catch(()=>{});
})();
function chCopy(text, btn){
  if(!navigator.clipboard) return;
  navigator.clipboard.writeText(text).then(()=>{
    if(btn){ const old=btn.textContent; btn.textContent='Copié !'; setTimeout(()=>btn.textContent=old, 1400); }
  });
}
function chFmtHash(h){
  h = Number(h||0);
  if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
  if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
  if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
  return Math.round(h)+' mol/s';
}
function chShort(s, a=10, b=6){
  if(!s) return '—';
  s = String(s);
  return s.length > a+b+3 ? s.slice(0,a)+'…'+s.slice(-b) : s;
}
function chAgo(ts){
  if(!ts) return '—';
  const sec = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
  if(sec < 60) return sec+' s';
  if(sec < 3600) return Math.floor(sec/60)+' min';
  if(sec < 86400) return Math.floor(sec/3600)+' h';
  return Math.floor(sec/86400)+' j';
}
</script>
<script src="/i18n.js"></script>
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
      <div class="k">Affinité MolHash-V2</div><div class="v mono c-purple"><strong>${aff}</strong></div>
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
  // Try tx first, then block hash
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
  }).join('') || '<tr><td colspan="4" class="muted">Aucune transaction récente.</td></tr>';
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
<title>Portail Scientifique (AutoDock Vina 1.2.7 &amp; RDKit) — CuraHash</title>
<link rel="stylesheet" href="/theme.css">
</head>
<body>
<header class="ch-header">
  <nav class="ch-nav">
    <a class="ch-brand" href="/">
      <img src="/logo.svg" alt="CuraHash">
      <span>CuraHash</span>
      <span class="ch-tag">Testnet</span>
    </a>
    <div class="ch-links">
      <a href="/" class="">Accueil</a>
      <a href="/pool" class="">Minage</a>
      <a href="/blocks" class="">Blocs</a>
      <a href="/explorer" class="">Explorateur</a>
      <a href="/science" class="active">Science</a>
      <a href="/wallet" class="">Wallet</a>
      <a href="https://github.com/Curahash/curahash#readme" target="_blank" rel="noopener">Docs</a>
    </div>
    <div class="ch-nav-right">
      <span class="ch-net-pill" id="chNetPill" title="État du réseau CuraHash"><span class="ch-dot"></span><span id="chNetHeight">En ligne</span></span>
      <a class="ch-btn ch-btn-primary ch-btn-sm" href="/pool">Commencer à miner</a>
    </div>
  </nav>
</header>

<main class="wrap">
  <div class="ch-page-head">
    <div>
      <h1>Portail Scientifique CuraHash</h1>
      <p>Criblage déterministe MolHash-V2 · Recertification 3D AutoDock Vina 1.2.7 + filtres médicinaux RDKit (PAINS, Brenk, Lipinski, Veber)</p>
    </div>
    <div style="display:flex;gap:8px;flex-wrap:wrap">
      <a class="ch-btn ch-btn-teal ch-btn-sm" href="/api/certified.sdf">Télécharger Multi-SDF 3D</a>
      <a class="ch-btn ch-btn-sm" href="/api/certified/bundle.json">Bundle FAIR JSON</a>
      <a class="ch-btn ch-btn-sm" href="/api/discoveries.csv">Export CSV</a>
    </div>
  </div>

  <!-- Honest In-Silico Scientific Notice -->
  <div class="ch-card" style="padding:12px 16px;margin-bottom:16px;border-color:rgba(167,139,250,.35);background:rgba(167,139,250,.06)">
    <span class="ch-badge ch-badge-purple" style="margin-right:8px">Transparence Scientifique</span>
    <span class="small muted">Les affinités publiées sont des <strong>prédictions informatiques <em>in silico</em></strong> destinées à orienter le criblage expérimental en laboratoire (<em>wet-lab</em>) ; elles ne constituent pas des médicaments validés cliniquement.</span>
  </div>

  <!-- Scientific Dashboard KPIs -->
  <div class="ch-kpi-grid ch-kpi-grid-5">
    <div class="ch-kpi"><div class="ch-kpi-lbl">Cibles PDB</div><div class="ch-kpi-val c-purple" id="scTargets">10</div><div class="ch-kpi-sub">RCSB Protein Data Bank</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Certifiées Vina</div><div class="ch-kpi-val c-green" id="scCert">—</div><div class="ch-kpi-sub">PAINS=0 · Brenk=0 · Veber</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Analysées 3D</div><div class="ch-kpi-val c-cyan" id="scTot">—</div><div class="ch-kpi-sub">AutoDock Vina 1.2.7</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Blocs Scientifiques</div><div class="ch-kpi-val" id="scBlocks">—</div><div class="ch-kpi-sub">Candidats on-chain</div></div>
    <div class="ch-kpi"><div class="ch-kpi-lbl">Meilleur Score Vina</div><div class="ch-kpi-val c-teal" id="scBest">—</div><div class="ch-kpi-sub">Plus négatif = plus fort</div></div>
  </div>

  <!-- Molecular Catalog -->
  <section class="ch-card" style="margin-top:16px">
    <div class="ch-card-head">
      <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
        <h2 class="ch-card-title">Catalogue Moléculaire Certifié</h2>
        <div class="ch-tabs" id="scTabs">
          <button class="ch-tab active" onclick="setScFilter('all',this)">Toutes</button>
          <button class="ch-tab" onclick="setScFilter('cert',this)">Certifiées uniquement</button>
        </div>
      </div>
      <input class="ch-input" style="max-width:260px" id="scSearch" placeholder="Filtrer PDB, famille ou SMILES…" oninput="renderMols()">
    </div>
    <div class="ch-table-wrap">
      <table class="ch-table">
        <thead>
          <tr><th>Statut</th><th>Cible PDB</th><th>Score Vina</th><th>Famille &amp; SMILES</th><th>Filtres Médicinaux</th><th>3D &amp; Fiche</th></tr>
        </thead>
        <tbody id="scBody"><tr><td colspan="6" class="muted">Chargement…</td></tr></tbody>
      </table>
    </div>
  </section>

  <!-- 10 PDB Campaigns Grid -->
  <div class="ch-section-head">
    <h2>10 Cibles Thérapeutiques PDB</h2>
    <span class="small muted">Rotation déterministe sur chaque bloc CuraHash</span>
  </div>
  <div class="ch-grid-3" id="scCamps"></div>
</main>

<!-- Detailed Molecule Modal + BibTeX -->
<div class="ch-modal-bg" id="molModal" onclick="if(event.target===this)this.classList.remove('open')">
  <div class="ch-modal">
    <div class="ch-card-head">
      <h2 class="ch-card-title" id="mmTitle">Fiche Moléculaire</h2>
      <button class="ch-btn ch-btn-sm" onclick="document.getElementById('molModal').classList.remove('open')">Fermer ✕</button>
    </div>
    <div class="ch-kv-grid" id="mmKv"></div>
    <div style="margin-top:14px">
      <div class="small muted">Citation BibTeX :</div>
      <div class="ch-code-box" id="mmBib"></div>
    </div>
  </div>
</div>

<footer class="ch-footer">
  <div class="ch-footer-inner">
    <div>
      <a class="ch-brand" href="/" style="margin-bottom:10px">
        <img src="/logo.svg" alt="CuraHash"><span>CuraHash</span>
      </a>
      <p class="muted small" style="max-width:320px;margin:8px 0 0">
        Blockchain Proof-of-Useful-Work dédiée au criblage moléculaire déterministe (MolHash-V2 · 10 cibles PDB · certification AutoDock Vina 1.2.7). Les candidats calculés <em>in silico</em> ne constituent pas des médicaments validés cliniquement.
      </p>
    </div>
    <div>
      <h4>Réseau</h4>
      <ul>
        <li><a href="/pool">Pool de minage (PPLNS / SOLO)</a></li>
        <li><a href="/blocks">Blocs minés</a></li>
        <li><a href="/explorer">Explorateur blockchain</a></li>
        <li><a href="/wallet">Web Wallet non-custodial</a></li>
      </ul>
    </div>
    <div>
      <h4>Science &amp; Données</h4>
      <ul>
        <li><a href="/science">Portail scientifique</a></li>
        <li><a href="/api/discoveries.csv">Export découvertes (CSV)</a></li>
        <li><a href="/api/certified.sdf">Poses 3D Vina (Multi-SDF)</a></li>
        <li><a href="/api/certified/bundle.json">Bundle FAIR (JSON)</a></li>
      </ul>
    </div>
    <div>
      <h4>Développeurs &amp; Communauté</h4>
      <ul>
        <li><a href="https://github.com/Curahash/curahash" target="_blank" rel="noopener">GitHub (Open-Source)</a></li>
        <li><a href="https://discord.gg/QcXWVRxj5U" target="_blank" rel="noopener">Discord officiel</a></li>
        <li><a href="/api/info">API publique (/api/info)</a></li>
        <li><a href="/downloads/curahash-linux-x86_64.tar.gz">Télécharger le mineur Linux</a></li>
      </ul>
    </div>
  </div>
  <div class="ch-footer-bot">
    <span>CuraHash Protocol · MolHash-V2 (1.07B) · 100 % Fair-Launch (0 % préminage)</span>
    <span>Testnet actif · Transition Mainnet à 20 000 blocs ou 27 janv. 2027</span>
  </div>
</footer>
<script>
(function(){
  fetch('/api/info').then(r=>r.json()).then(d=>{
    const el=document.getElementById('chNetHeight');
    if(el && d && d.height!=null) el.textContent='Bloc #' + Number(d.height).toLocaleString();
  }).catch(()=>{});
})();
function chCopy(text, btn){
  if(!navigator.clipboard) return;
  navigator.clipboard.writeText(text).then(()=>{
    if(btn){ const old=btn.textContent; btn.textContent='Copié !'; setTimeout(()=>btn.textContent=old, 1400); }
  });
}
function chFmtHash(h){
  h = Number(h||0);
  if(h>=1e9) return (h/1e9).toFixed(2)+' G mol/s';
  if(h>=1e6) return (h/1e6).toFixed(2)+' M mol/s';
  if(h>=1e3) return (h/1e3).toFixed(1)+' k mol/s';
  return Math.round(h)+' mol/s';
}
function chShort(s, a=10, b=6){
  if(!s) return '—';
  s = String(s);
  return s.length > a+b+3 ? s.slice(0,a)+'…'+s.slice(-b) : s;
}
function chAgo(ts){
  if(!ts) return '—';
  const sec = Math.max(0, Math.floor(Date.now()/1000 - Number(ts)));
  if(sec < 60) return sec+' s';
  if(sec < 3600) return Math.floor(sec/60)+' min';
  if(sec < 86400) return Math.floor(sec/3600)+' h';
  return Math.floor(sec/86400)+' j';
}
</script>
<script src="/i18n.js"></script>
<script>
let allMols = [], scFilter = 'all';

function setScFilter(f, btn){
  scFilter = f;
  document.querySelectorAll('#scTabs .ch-tab').forEach(b=>b.classList.remove('active'));
  if(btn) btn.classList.add('active');
  renderMols();
}

function openMolModal(idx){
  const m = allMols[idx]; if(!m) return;
  document.getElementById('mmTitle').textContent = (m.scaffold||m.family||'Candidat') + ' · ' + (m.pdb||m.target_id||'');
  const sdfBtn = m.sdf_file ? `<a class="ch-btn ch-btn-teal ch-btn-sm" href="/api/certified/${encodeURIComponent(m.sdf_file)}">Télécharger .SDF 3D</a>` : '';
  document.getElementById('mmKv').innerHTML = `
    <div class="k">SMILES</div><div class="v mono">${m.smiles||'—'}</div>
    <div class="k">InChIKey</div><div class="v mono">${m.inchikey||'—'}</div>
    <div class="k">Cible PDB</div><div class="v mono">${m.pdb||m.target_id||'—'}</div>
    <div class="k">Score Vina 1.2.7</div><div class="v mono c-teal"><strong>${m.vina_kcal!=null?Number(m.vina_kcal).toFixed(3)+' kcal/mol':'—'}</strong></div>
    <div class="k">Masse / LogP</div><div class="v mono">${m.mw_da!=null?Number(m.mw_da).toFixed(1)+' Da':'—'} · LogP ${m.logp!=null?Number(m.logp).toFixed(2):'—'}</div>
    <div class="k">Filtres RDKit</div><div class="v">PAINS=${m.pains_clean?'OK':'Alerte'} · Brenk=${m.brenk_clean?'OK':'Alerte'} · Lipinski=${m.lipinski?'OK':'Non'} · Veber=${m.veber?'OK':'Non'}</div>
    <div class="k">Exports</div><div class="v" style="display:flex;gap:8px;flex-wrap:wrap">${sdfBtn} <a class="ch-btn ch-btn-sm" href="https://pubchem.ncbi.nlm.nih.gov/#query=${encodeURIComponent(m.inchikey||m.smiles||'')}" target="_blank" rel="noopener">PubChem</a></div>`;
  const bib = `@misc{curahash_${(m.pdb||'pdb').toLowerCase()}_${idx}, title={CuraHash In-Silico Candidate ${m.scaffold||m.ligand_hash||''} for PDB ${m.pdb||''}}, howpublished={https://curahash.be/science}, note={AutoDock Vina 1.2.7 score ${m.vina_kcal} kcal/mol, InChIKey ${m.inchikey||'N/A'}}}`;
  document.getElementById('mmBib').innerHTML = bib + `<button class="ch-btn ch-btn-sm ch-copy-btn" onclick="chCopy(this.parentNode.childNodes[0].textContent,this)">Copier</button>`;
  document.getElementById('molModal').classList.add('open');
}

function renderMols(){
  const q = (document.getElementById('scSearch').value||'').trim().toLowerCase();
  const rows = allMols.map((m,i)=>[m,i]).filter(([m])=>{
    if(scFilter==='cert' && !m.lab_certified) return false;
    if(q && !`${m.pdb||''} ${m.target_id||''} ${m.scaffold||''} ${m.smiles||''}`.toLowerCase().includes(q)) return false;
    return true;
  });
  document.getElementById('scBody').innerHTML = rows.map(([m,i])=>{
    const st = m.lab_certified ? '<span class="ch-badge ch-badge-green">Certifiée</span>' : '<span class="ch-badge">Analysée</span>';
    const filt = `<span class="ch-badge ${m.pains_clean?'ch-badge-green':'ch-badge-red'}">PAINS</span> <span class="ch-badge ${m.brenk_clean?'ch-badge-green':'ch-badge-amber'}">Brenk</span> <span class="ch-badge ${m.lipinski?'ch-badge-teal':''}">Lipinski</span>`;
    return `<tr>
      <td>${st}</td>
      <td class="mono"><strong>${m.pdb||m.target_id||'—'}</strong></td>
      <td class="mono c-teal"><strong>${m.vina_kcal!=null?Number(m.vina_kcal).toFixed(2)+' kcal/mol':'—'}</strong></td>
      <td>
        <div><strong>${m.scaffold||m.family||'Ligand'}</strong></div>
        <div class="mono small muted" style="cursor:pointer" title="Cliquer pour copier SMILES" onclick="chCopy('${(m.smiles||'').replace(/'/g,'')}',null)">${chShort(m.smiles,28,10)}</div>
      </td>
      <td>${filt}</td>
      <td style="white-space:nowrap">
        <button class="ch-btn ch-btn-sm" onclick="openMolModal(${i})">Fiche</button>
        ${m.sdf_file?`<a class="ch-btn ch-btn-teal ch-btn-sm" href="/api/certified/${encodeURIComponent(m.sdf_file)}">.SDF</a>`:''}
      </td>
    </tr>`;
  }).join('') || '<tr><td colspan="6" class="muted">Aucune molécule pour ce filtre.</td></tr>';
}

async function loadScience(){
  const [cert, camps, info] = await Promise.all([
    fetch('/api/certified').then(r=>r.json()).catch(()=>({molecules:[]})),
    fetch('/api/campaigns').then(r=>r.json()).catch(()=>({campaigns:[]})),
    fetch('/api/info').then(r=>r.json()).catch(()=>({})),
  ]);
  allMols = cert.molecules || [];
  document.getElementById('scTargets').textContent = (camps.campaigns||[]).length || 10;
  document.getElementById('scCert').textContent = Number(cert.lab_certified ?? allMols.filter(m=>m.lab_certified).length);
  document.getElementById('scTot').textContent = Number(cert.count ?? allMols.length);
  document.getElementById('scBlocks').textContent = Number(info.discoveries_count ?? info.height ?? 0).toLocaleString();
  const best = allMols.reduce((b,m)=> (m.vina_kcal!=null && m.vina_kcal < b) ? m.vina_kcal : b, 0);
  document.getElementById('scBest').textContent = best < 0 ? best.toFixed(2)+' kcal/mol' : '—';
  renderMols();

  document.getElementById('scCamps').innerHTML = (camps.campaigns||[]).map(c=>`
    <div class="ch-card">
      <div class="ch-card-head">
        <strong>${c.name||c.target_id}</strong>
        <a class="ch-badge ch-badge-purple mono" href="https://www.rcsb.org/structure/${c.pdb||''}" target="_blank" rel="noopener">PDB ${c.pdb||'—'}</a>
      </div>
      <div class="small muted" style="margin-bottom:10px">${c.disease||''}</div>
      <div class="ch-kv-grid">
        <div class="k">Meilleure affinité</div><div class="v mono c-teal">${c.best_affinity_kcal!=null?Number(c.best_affinity_kcal).toFixed(2)+' kcal/mol':'—'}</div>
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
:root{
  --bg:#080D18; --surface:#111C2D; --surface2:#162338; --border:#243249;
  --text:#f1f5f9; --muted:#94a3b8; --teal:#14b8a6; --teal-dark:#2dd4bf;
  --cyan:#22D3EE; --indigo:#818cf8; --amber:#f59e0b; --red:#f87171;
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
</script><script src="/i18n.js"></script></body></html>"###;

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

const THEME_CSS: &str = r###"@import url('https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700;800&family=JetBrains+Mono:wght@400;500;600&display=swap');

:root {
  --bg: #080D18;
  --bg-2: #0D1524;
  --surface: #111C2D;
  --surface-2: #162338;
  --border: #243249;
  --border-hi: #334866;
  --cyan: #22D3EE;
  --teal: #14B8A6;
  --green: #22C55E;
  --purple: #A78BFA;
  --amber: #F59E0B;
  --red: #EF4444;
  --text: #F1F5F9;
  --muted: #94A3B8;
  --muted-2: #64748B;
  --radius: 12px;
  --radius-sm: 8px;
  --shadow: 0 8px 28px rgba(0, 0, 0, .35);
}

*, *::before, *::after { box-sizing: border-box; }
html { scroll-behavior: smooth; }
body {
  margin: 0;
  font-family: 'Inter', system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif;
  font-size: 14px;
  line-height: 1.55;
  background: var(--bg);
  color: var(--text);
  -webkit-font-smoothing: antialiased;
  overflow-x: hidden;
}

a { color: var(--cyan); text-decoration: none; transition: color .15s; }
a:hover { color: #67E8F9; text-decoration: underline; }
.mono { font-family: 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, monospace; }
.tnum { font-variant-numeric: tabular-nums; }
.muted { color: var(--muted); }
.small { font-size: 12px; }
.wrap { max-width: 1280px; margin: 0 auto; padding: 0 24px 64px; }

/* Sticky Professional Navbar */
.ch-header {
  position: sticky; top: 0; z-index: 50;
  background: rgba(8, 13, 24, .88);
  backdrop-filter: blur(14px);
  border-bottom: 1px solid var(--border);
}
.ch-nav {
  max-width: 1280px; margin: 0 auto; padding: 12px 24px;
  display: flex; align-items: center; justify-content: space-between; gap: 16px;
}
.ch-brand {
  display: inline-flex; align-items: center; gap: 10px;
  font-weight: 800; font-size: 17px; letter-spacing: -.02em; color: var(--text);
  text-decoration: none !important; white-space: nowrap;
}
.ch-brand img { width: 28px; height: 28px; border-radius: 7px; }
.ch-brand .ch-tag {
  font-size: 10px; font-weight: 700; letter-spacing: .05em; text-transform: uppercase;
  padding: 2px 7px; border-radius: 6px;
  color: var(--cyan); background: rgba(34, 211, 238, .1); border: 1px solid rgba(34, 211, 238, .25);
}
.ch-links { display: flex; align-items: center; gap: 2px; flex-wrap: wrap; }
.ch-links a {
  color: var(--muted); font-weight: 500; font-size: 13.5px;
  padding: 7px 12px; border-radius: var(--radius-sm);
  text-decoration: none !important; transition: background .15s, color .15s;
}
.ch-links a:hover { color: var(--text); background: var(--surface); }
.ch-links a.active {
  color: var(--text); background: var(--surface-2);
  border: 1px solid var(--border-hi);
}
.ch-nav-right { display: flex; align-items: center; gap: 10px; }
.ch-net-pill {
  display: inline-flex; align-items: center; gap: 7px;
  font-size: 12px; font-weight: 600; color: var(--muted);
  background: var(--bg-2); border: 1px solid var(--border);
  padding: 5px 10px; border-radius: var(--radius-sm); white-space: nowrap;
}
.ch-dot {
  width: 7px; height: 7px; border-radius: 50%; background: var(--green);
  box-shadow: 0 0 0 3px rgba(34, 197, 94, .18);
}

/* Buttons */
.ch-btn {
  display: inline-flex; align-items: center; justify-content: center; gap: 7px;
  font-family: inherit; font-weight: 600; font-size: 13px;
  padding: 8px 15px; border-radius: var(--radius-sm); cursor: pointer;
  border: 1px solid var(--border); background: var(--surface); color: var(--text);
  text-decoration: none !important; transition: background .15s, border-color .15s, transform .08s;
  white-space: nowrap;
}
.ch-btn:hover { background: var(--surface-2); border-color: var(--border-hi); color: var(--text); }
.ch-btn:active { transform: translateY(1px); }
.ch-btn-primary {
  background: var(--cyan); color: #04101D !important; border-color: var(--cyan); font-weight: 700;
}
.ch-btn-primary:hover { background: #67E8F9; border-color: #67E8F9; color: #04101D !important; }
.ch-btn-teal {
  background: rgba(20, 184, 166, .14); color: var(--teal); border-color: rgba(20, 184, 166, .35);
}
.ch-btn-teal:hover { background: rgba(20, 184, 166, .22); color: #2DD4BF; }
.ch-btn-sm { padding: 5px 10px; font-size: 12px; }

/* Cards & Surfaces */
.ch-card {
  background: var(--surface); border: 1px solid var(--border);
  border-radius: var(--radius); padding: 20px;
}
.ch-card-head {
  display: flex; align-items: center; justify-content: space-between;
  gap: 12px; flex-wrap: wrap; margin-bottom: 14px;
}
.ch-card-title { margin: 0; font-size: 15px; font-weight: 700; letter-spacing: -.01em; color: var(--text); }
.ch-section-head {
  display: flex; align-items: flex-end; justify-content: space-between;
  gap: 16px; flex-wrap: wrap; margin: 28px 0 14px;
}
.ch-section-head h2 { margin: 0; font-size: 18px; font-weight: 700; letter-spacing: -.02em; }
.ch-page-head {
  padding: 24px 0 18px; border-bottom: 1px solid var(--border); margin-bottom: 20px;
  display: flex; align-items: flex-end; justify-content: space-between; gap: 16px; flex-wrap: wrap;
}
.ch-page-head h1 { margin: 0; font-size: 24px; font-weight: 800; letter-spacing: -.025em; }
.ch-page-head p { margin: 4px 0 0; color: var(--muted); font-size: 13.5px; }

/* StatCard / KPI Grids */
.ch-kpi-grid {
  display: grid; gap: 12px;
  grid-template-columns: repeat(4, minmax(0, 1fr));
}
.ch-kpi-grid-5 { grid-template-columns: repeat(5, minmax(0, 1fr)); }
.ch-kpi-grid-6 { grid-template-columns: repeat(6, minmax(0, 1fr)); }
.ch-kpi-grid-7 { grid-template-columns: repeat(7, minmax(0, 1fr)); }
.ch-kpi {
  background: var(--surface); border: 1px solid var(--border);
  border-radius: var(--radius); padding: 14px 16px;
  display: flex; flex-direction: column; gap: 4px;
  transition: border-color .15s;
}
.ch-kpi:hover { border-color: var(--border-hi); }
.ch-kpi-lbl {
  font-size: 11px; font-weight: 600; text-transform: uppercase; letter-spacing: .04em;
  color: var(--muted); display: flex; align-items: center; justify-content: space-between; gap: 6px;
}
.ch-kpi-val {
  font-size: 21px; font-weight: 800; letter-spacing: -.02em; color: var(--text);
  font-variant-numeric: tabular-nums; line-height: 1.2;
}
.ch-kpi-sub { font-size: 11.5px; color: var(--muted); font-variant-numeric: tabular-nums; }
.c-cyan { color: var(--cyan) !important; }
.c-teal { color: var(--teal) !important; }
.c-green { color: var(--green) !important; }
.c-purple { color: var(--purple) !important; }
.c-amber { color: var(--amber) !important; }
.c-red { color: var(--red) !important; }

/* Badges */
.ch-badge {
  display: inline-flex; align-items: center; gap: 5px;
  font-size: 11px; font-weight: 600; padding: 2px 8px; border-radius: 6px;
  border: 1px solid var(--border); background: var(--bg-2); color: var(--muted);
  white-space: nowrap;
}
.ch-badge-cyan { color: var(--cyan); background: rgba(34, 211, 238, .1); border-color: rgba(34, 211, 238, .28); }
.ch-badge-teal { color: var(--teal); background: rgba(20, 184, 166, .12); border-color: rgba(20, 184, 166, .3); }
.ch-badge-green { color: var(--green); background: rgba(34, 197, 94, .12); border-color: rgba(34, 197, 94, .3); }
.ch-badge-purple { color: var(--purple); background: rgba(167, 139, 250, .12); border-color: rgba(167, 139, 250, .3); }
.ch-badge-amber { color: var(--amber); background: rgba(245, 158, 11, .12); border-color: rgba(245, 158, 11, .3); }
.ch-badge-red { color: var(--red); background: rgba(239, 68, 68, .12); border-color: rgba(239, 68, 68, .3); }

/* Tables */
.ch-table-wrap { width: 100%; overflow-x: auto; -webkit-overflow-scrolling: touch; }
.ch-table { width: 100%; border-collapse: collapse; font-size: 13px; font-variant-numeric: tabular-nums; }
.ch-table th {
  text-align: left; font-size: 11px; font-weight: 600; text-transform: uppercase;
  letter-spacing: .04em; color: var(--muted); padding: 10px 12px;
  border-bottom: 1px solid var(--border); white-space: nowrap;
  background: var(--bg-2);
}
.ch-table th.sortable { cursor: pointer; user-select: none; }
.ch-table th.sortable:hover { color: var(--text); }
.ch-table td {
  padding: 11px 12px; border-bottom: 1px solid rgba(36, 50, 73, .6);
  vertical-align: middle; color: var(--text);
}
.ch-table tbody tr:hover { background: rgba(22, 35, 56, .65); }
.ch-table tbody tr.clickable { cursor: pointer; }

/* Inputs, Search & Tabs */
.ch-input {
  width: 100%; background: var(--bg-2); color: var(--text);
  border: 1px solid var(--border); border-radius: var(--radius-sm);
  padding: 9px 13px; font-family: inherit; font-size: 13.5px; outline: none;
  transition: border-color .15s;
}
.ch-input:focus { border-color: var(--cyan); }
.ch-search-row { display: flex; gap: 8px; align-items: center; }
.ch-tabs {
  display: inline-flex; background: var(--bg-2); border: 1px solid var(--border);
  border-radius: var(--radius-sm); padding: 3px; gap: 2px;
}
.ch-tab {
  border: 0; background: transparent; color: var(--muted); font-family: inherit;
  font-size: 12px; font-weight: 600; padding: 5px 11px; border-radius: 6px;
  cursor: pointer; transition: background .15s, color .15s;
}
.ch-tab:hover { color: var(--text); }
.ch-tab.active { background: var(--surface-2); color: var(--cyan); }

/* Code / Copy block */
.ch-code-box {
  position: relative; background: var(--bg-2); border: 1px solid var(--border);
  border-radius: var(--radius-sm); padding: 12px 90px 12px 14px;
  font-family: 'JetBrains Mono', monospace; font-size: 12.5px; color: #CBD5E1;
  overflow-x: auto; white-space: pre; margin: 8px 0;
}
.ch-code-box .ch-copy-btn {
  position: absolute; top: 8px; right: 8px;
}

/* Two/Three column grids */
.ch-grid-2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; }
.ch-grid-3 { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 16px; }

/* Progress Bar */
.ch-progress { width: 100%; height: 7px; background: var(--bg-2); border-radius: 99px; overflow: hidden; border: 1px solid var(--border); }
.ch-progress-fill { height: 100%; background: linear-gradient(90deg, var(--teal), var(--cyan)); border-radius: 99px; transition: width .3s; }

/* Pagination */
.ch-pagination { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-top: 14px; flex-wrap: wrap; }

/* Modal */
.ch-modal-bg {
  position: fixed; inset: 0; z-index: 100; background: rgba(4, 8, 16, .78);
  backdrop-filter: blur(6px); display: none; align-items: center; justify-content: center; padding: 20px;
}
.ch-modal-bg.open { display: flex; }
.ch-modal {
  background: var(--surface); border: 1px solid var(--border-hi); border-radius: var(--radius);
  max-width: 760px; width: 100%; max-height: 88vh; overflow-y: auto; padding: 22px 24px;
  box-shadow: var(--shadow);
}
.ch-kv-grid { display: grid; grid-template-columns: 165px 1fr; gap: 8px 14px; font-size: 13px; }
.ch-kv-grid .k { color: var(--muted); font-weight: 600; }
.ch-kv-grid .v { color: var(--text); word-break: break-all; }

/* Footer */
.ch-footer {
  border-top: 1px solid var(--border); background: var(--bg-2); margin-top: 56px; padding: 36px 24px 28px;
}
.ch-footer-inner {
  max-width: 1280px; margin: 0 auto; display: grid;
  grid-template-columns: 1.5fr repeat(3, 1fr); gap: 28px;
}
.ch-footer h4 { margin: 0 0 10px; font-size: 12px; font-weight: 700; text-transform: uppercase; letter-spacing: .05em; color: var(--text); }
.ch-footer ul { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 7px; }
.ch-footer li a { color: var(--muted); font-size: 13px; }
.ch-footer li a:hover { color: var(--cyan); }
.ch-footer-bot {
  max-width: 1280px; margin: 24px auto 0; padding-top: 16px;
  border-top: 1px solid var(--border); display: flex; justify-content: space-between;
  flex-wrap: wrap; gap: 10px; font-size: 12px; color: var(--muted-2);
}

/* Mobile Nav Toggle */
.ch-burger { display: none; }

@media (max-width: 1080px) {
  .ch-kpi-grid-7, .ch-kpi-grid-6, .ch-kpi-grid-5 { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .ch-kpi-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .ch-grid-3 { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .ch-footer-inner { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}
@media (max-width: 720px) {
  .wrap { padding: 0 14px 48px; }
  .ch-nav { padding: 10px 14px; flex-wrap: wrap; }
  .ch-links { width: 100%; order: 3; overflow-x: auto; flex-wrap: nowrap; padding-bottom: 2px; }
  .ch-net-pill { display: none; }
  .ch-kpi-grid, .ch-kpi-grid-5, .ch-kpi-grid-6, .ch-kpi-grid-7 { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .ch-grid-2, .ch-grid-3, .ch-footer-inner { grid-template-columns: 1fr; }
  .ch-kv-grid { grid-template-columns: 1fr; }
  .ch-search-row { flex-direction: column; align-items: stretch; }
}
"###;
