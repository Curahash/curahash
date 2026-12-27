//! JSON-RPC API, Pool Operator REST API, and built-in CuraHash Project Website + Live Explorer.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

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
        .route("/explorer", get(explorer_page))
        .route("/wallet", get(wallet_page))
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
        .route("/api/blocks", get(api_blocks))
        .route("/api/campaigns", get(api_campaigns))
        .route("/api/discoveries", get(api_discoveries))
        .route("/api/discoveries.csv", get(api_discoveries_csv))
        .route("/api/pool/stats", get(api_pool_stats))
        .route("/api/pool/workers", get(api_pool_workers))
        .route("/api/pool/miner/:address", get(api_pool_miner))
        .with_state(state)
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
            let pool = st.pool.read().await.stats();
            Ok(serde_json::json!({
                "name": "CuraHash",
                "ticker": "CURA",
                "algorithm": "MolHash-V1",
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
            let worker = params["worker"].as_str().unwrap_or("worker");
            validate_address(miner_address)?;
            let (payouts, pool_mode) = {
                let p = st.pool.read().await;
                (p.pplns_weights(), p.mode)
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
            let worker = params["worker"].as_str().unwrap_or("worker");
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
                .worker_share_difficulty(address, worker, block.header.difficulty);
            let (is_valid_share, is_valid_block, cand, net_diff) = {
                let c = st.chain.read().await;
                if block.header.height != c.height() + 1 || block.header.prev_hash != c.tip().block_hash() {
                    st.pool.write().await.record_reject(address, worker);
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
                if c.accept_block(block.clone()).is_ok() {
                    block_accepted = true;
                    st.pool.write().await.blocks_found += 1;
                    st.p2p.broadcast(P2pMsg::NewBlock { block });
                }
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
            let worker = params["worker"].as_str().unwrap_or("solo");
            let reported_lps = params["hashrate_lps"].as_f64().unwrap_or(0.0);
            let cand = {
                let mut c = st.chain.write().await;
                c.accept_block(block.clone())?
            };
            {
                let mut pool = st.pool.write().await;
                pool.blocks_found += 1;
                let _ = pool.record_share(
                    &block.header.miner_address,
                    worker,
                    block.header.prev_hash,
                    block.header.nonce,
                    &block.header.target_id,
                    block.header.difficulty,
                    cand.affinity_mkcal,
                    reported_lps,
                    block.header.difficulty,
                );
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
    Json(serde_json::json!({ "blocks": recent }))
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




const CERTIFIED_DIR: &str = "/tmp/curahash_test/certified";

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

async fn pool_page() -> impl IntoResponse {
    html_with_csp(POOL_HTML)
}

async fn explorer_page() -> impl IntoResponse {
    html_with_csp(EXPLORER_HTML)
}

async fn wallet_page() -> impl IntoResponse {
    html_with_csp(WALLET_HTML)
}

const SITE_HTML: &str = r##"<!doctype html>
<html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CuraHash (CURA) — PoUW Découverte Moléculaire Open-Source</title>
<style>
:root{--bg:#060a14;--bg2:#0c1324;--card:#10192d;--line:#1e2c48;--text:#e6edf8;--muted:#8b9dc3;--accent:#22d3ee;--green:#10b981;--amber:#f59e0b;--purple:#a78bfa}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,sans-serif;background:radial-gradient(ellipse at top,#0f1c38 0%,var(--bg) 55%);color:var(--text);line-height:1.6}
a{color:var(--accent);text-decoration:none}
.nav{position:sticky;top:0;z-index:20;display:flex;align-items:center;justify-content:space-between;padding:14px 28px;background:rgba(6,10,20,.88);backdrop-filter:blur(12px);border-bottom:1px solid var(--line)}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;letter-spacing:-.02em;color:#fff}
.brand .dot{width:10px;height:10px;border-radius:50%;background:var(--green);box-shadow:0 0 12px var(--green)}
.links{display:flex;gap:8px;flex-wrap:wrap}
.links a{padding:7px 14px;border-radius:8px;color:var(--muted);font-weight:600;font-size:14px;transition:.15s}
.links a:hover,.links a.active{background:rgba(34,211,238,.12);color:#fff}
.links a.cta{background:linear-gradient(135deg,#06b6d4,#10b981);color:#04101d}
.wrap{max-width:1180px;margin:0 auto;padding:36px 24px 72px}
.hero{text-align:center;padding:36px 12px 28px}
.badge{display:inline-flex;align-items:center;gap:8px;padding:5px 14px;border-radius:999px;background:rgba(16,185,129,.12);border:1px solid rgba(16,185,129,.35);color:#6ee7b7;font-size:12px;font-weight:700;margin-bottom:16px}
h1{font-size:clamp(30px,5vw,52px);line-height:1.1;margin:0 0 16px;letter-spacing:-.03em;background:linear-gradient(135deg,#fff 30%,#67e8f9 100%);-webkit-background-clip:text;-webkit-text-fill-color:transparent}
.sub{max-width:740px;margin:0 auto 28px;color:var(--muted);font-size:17px}
.btns{display:flex;gap:12px;justify-content:center;flex-wrap:wrap}
.btn{padding:12px 22px;border-radius:10px;font-weight:700;font-size:14px;border:1px solid var(--line);background:var(--card);color:#fff;transition:.15s}
.btn.primary{background:linear-gradient(135deg,#06b6d4,#10b981);border:none;color:#04101d}
.btn:hover{transform:translateY(-1px);border-color:var(--accent)}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:14px;margin:32px 0}
.kpi{background:var(--card);border:1px solid var(--line);border-radius:14px;padding:18px}
.kpi .lbl{font-size:12px;color:var(--muted);text-transform:uppercase;letter-spacing:.05em}
.kpi .val{font-size:24px;font-weight:800;margin-top:4px;color:#fff}
.kpi .subv{font-size:12px;color:var(--accent);margin-top:2px}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(320px,1fr));gap:18px;margin-top:22px}
.card{background:var(--card);border:1px solid var(--line);border-radius:16px;padding:24px}
.card h2{margin:0 0 12px;font-size:19px;color:#fff}
.card p,.card li{color:var(--muted);font-size:14px}
table{width:100%;border-collapse:collapse;font-size:13px;margin-top:10px}
th,td{padding:10px 8px;border-bottom:1px solid var(--line);text-align:left}
th{color:var(--muted);font-weight:600;font-size:12px;text-transform:uppercase}
.pill{display:inline-block;padding:2px 8px;border-radius:999px;font-size:11px;font-weight:700}
.pill-g{background:rgba(16,185,129,.15);color:#6ee7b7}
.pill-c{background:rgba(34,211,238,.15);color:#67e8f9}
.pill-a{background:rgba(245,158,11,.15);color:#fcd34d}
.code{background:#070c18;border:1px solid var(--line);border-radius:10px;padding:12px 14px;font-family:ui-monospace,monospace;font-size:12px;color:#a5f3fc;overflow-x:auto}
footer{text-align:center;color:var(--muted);font-size:12px;margin-top:48px;padding-top:24px;border-top:1px solid var(--line)}
</style></head><body>
<nav class="nav">
  <div class="brand"><span class="dot"></span>CuraHash <span style="color:var(--accent)">CURA</span></div>
  <div class="links">
    <a href="/" class="active">Projet</a>
    <a href="/pool">Pool Minage</a>
    <a href="/explorer">Explorer &amp; Molécules</a>
    <a href="/wallet" class="cta">Web Wallet</a>
  </div>
</nav>
<div class="wrap">
  <section class="hero">
    <div class="badge" id="netBadge">TESTNET PRIVÉ v0.6.0 · 1 048 576 MOLÉCULES SMILES</div>
    <h1>La blockchain où chaque bloc crible de vraies molécules antibiotiques.</h1>
    <p class="sub"><strong>CuraHash (CURA)</strong> remplace le hashage stérile par <strong>MolHash-V1</strong> : un criblage moléculaire déterministe 100 % entier (bit-à-bit GPU NVIDIA/AMD/Intel et CPU) sur de vraies poches protéiques cristallographiques RCSB PDB.</p>
    <div class="btns">
      <a class="btn primary" href="/wallet">Ouvrir le Web Wallet</a>
      <a class="btn" href="/pool">Rejoindre la Pool Intégrée</a>
      <a class="btn" href="/explorer">Explorer les Molécules</a>
    </div>
  </section>

  <div class="kpis">
    <div class="kpi"><div class="lbl">Hauteur Chaîne</div><div class="val" id="kHeight">--</div><div class="subv" id="kNet">Chargement...</div></div>
    <div class="kpi"><div class="lbl">Hashrate Pool (GPU)</div><div class="val" id="kHr">--</div><div class="subv" id="kWorkers">--</div></div>
    <div class="kpi"><div class="lbl">Espace Chimique</div><div class="val">1 048 576</div><div class="subv">SMILES 100 % validés RDKit</div></div>
    <div class="kpi"><div class="lbl">Récompense / Bloc</div><div class="val">10 CURA</div><div class="subv">~21M phase halving + 0,5 tail</div></div>
    <div class="kpi"><div class="lbl">Programme Testeurs</div><div class="val">1 % (210k)</div><div class="subv">Genesis Mainnet plafonné</div></div>
  </div>

  <div class="grid2">
    <div class="card">
      <h2>Preuve Scientifique Indépendante (AutoDock Vina 1.2.7)</h2>
      <p>Évaluation reproductible (<code>scripts/benchmark_vina.py</code>, <code>exhaustiveness=8</code>) des découvertes live CuraHash sur les 3 protéines réelles RCSB PDB (<strong>1VQQ</strong> MRSA, <strong>4TZK</strong> tuberculose MDR-TB, <strong>3QGT</strong> paludisme PfDHFR) :</p>
      <table>
        <thead><tr><th>Groupe testé</th><th>Vina moyen</th><th>Meilleur</th><th>PAINS</th></tr></thead>
        <tbody>
          <tr><td><strong>Candidats CuraHash v0.5+ (n=15)</strong></td><td><span class="pill pill-g">-7,13 kcal/mol</span></td><td><strong>-8,49</strong></td><td>14/15 OK</td></tr>
          <tr><td>Antibiotiques cliniques réf. (n=6)</td><td><span class="pill pill-c">-6,11 kcal/mol</span></td><td>-7,64</td><td>6/6 OK</td></tr>
          <tr><td>Témoins négatifs / decoys (n=6)</td><td><span class="pill pill-a">-2,81 kcal/mol</span></td><td>-3,11</td><td>6/6 OK</td></tr>
          <tr><td><strong>Benchmark ChEMBL1849 (InhA, 8 actifs IC50&le;500nM vs 8 decoys)</strong></td><td><span class="pill pill-g">ROC-AUC 1,000</span></td><td><strong>-10,88</strong></td><td>EF25% 2,0&times;</td></tr>
        </tbody>
      </table>
      <p style="font-size:12px;margin-top:10px">Transparence scientifique : MolHash-V1 est un pré-filtre GPU déterministe validé par RDKit + AutoDock Vina + PAINS ; seule l'expérimentation <em>in vitro</em> valide un médicament.</p>
    </div>

    <div class="card">
      <h2>Architecture Égalitaire &amp; Programme Testeurs</h2>
      <ul>
        <li><strong>Chaque Node = la Pool :</strong> zéro serveur central, minage <strong>Solo</strong> ou <strong>PPLNS</strong> natif directement sur n'importe quel <code>cura-node</code> (API opérateurs incluse).</li>
        <li><strong>Mineur Tout-en-Un (OpenCL + CPU) :</strong> NVIDIA, AMD et Intel en 1 seul binaire, threads GPU 100 % indépendants (aucune carte n'attend une autre), <code>&lt; 250 Mio</code> VRAM.</li>
        <li><strong>Sécurité Wallet :</strong> clés Ed25519 100 % locales (<code>cura1...</code> Bech32m), signatures <code>CURAHASH_TX_V2</code> avec <code>chain_id</code> anti-rejeu, keystore chiffré AES-256-GCM.</li>
        <li><strong>Compromis Récompenses Testnet → Mainnet :</strong> <span class="pill pill-g">1 % plafonné (210 000 CURA max)</span> au Genesis Mainnet distribué au prorata des soldes Testnet vérifiés (plafond <strong>15 % / adresse</strong>, snapshot public <a href="/api/testnet/rewards.csv">CSV</a>), <strong>99 % minés en Fair Launch</strong>.</li>
      </ul>
    </div>
  </div>

  <div class="card" style="margin-top:16px">
    <h2>Pour les Laboratoires, Universités &amp; Écoles (Standard FAIR Open Science)</h2>
    <div class="grid2" style="margin-top:8px">
      <div>
        <h3 style="margin:0 0 6px;font-size:15px;color:#6ee7b7">Universités, Cours CURE &amp; ONG (Accès Libre)</h3>
        <ul>
          <li><strong>Zéro licence coûteuse :</strong> téléchargez en 1 clic le pack 3D <a href="/api/certified.sdf"><code>curahash_certified_3d.sdf</code></a> (ouvrable dans PyMOL, ChimeraX, Schrödinger) et le <a href="/api/certified/bundle.json"><code>bundle.json</code> FAIR</a> (BibTeX, <code>InChIKey</code>, <code>PDB_SHA256</code>, Vina 1.2.7).</li>
          <li><strong>Salle informatique / TP étudiant :</strong> un campus peut lancer <code>cura-miner</code> sur ses PC/GPU pour voter sur sa cible académique via <code>VoteCampaign</code>.</li>
          <li><strong>5 cibles OMS prioritaires vérifiées (SHA256) :</strong> MRSA (<code>1VQQ</code>), MDR-TB (<code>4TZK</code>), Paludisme (<code>3QGT</code>), <em>A. baumannii</em> (<code>3UE3</code>) et <em>P. aeruginosa</em> (<code>3UHM</code>).</li>
        </ul>
      </div>
      <div>
        <h3 style="margin:0 0 6px;font-size:15px;color:#38bdf8">Laboratoires Pharma &amp; Biotech (Campagnes Payantes CURA)</h3>
        <ul>
          <li><strong>Soumission de cible propriétaire :</strong> déposez votre protéine PDB via le <a href="/wallet">Web Wallet</a> (dépôt min. <code>100 CURA</code> : <strong>50 % brûlés</strong> + <strong>50 % reversés aux mineurs</strong>).</li>
          <li><strong>Option Embargo Confidentiel :</strong> clé d'embargo dédiée pour réserver la priorité R&amp;D avant publication open-source.</li>
          <li><strong>Validation reproductible :</strong> chaque candidat est accompagné de son <code>InChIKey</code>, filtres PAINS/Brenk/Veber/Lipinski, pose 3D <code>.SDF</code> et score AutoDock Vina <code>1.2.7</code>.</li>
        </ul>
      </div>
    </div>
  </div>

  <footer>CuraHash Open-Source (MIT) · Standard FAIR · <a href="/api/info">/api/info</a> · <a href="/api/certified.sdf">certified_3d.sdf</a> · <a href="/api/certified/bundle.json">fair_bundle.json</a> · <a href="/api/discoveries.csv">discoveries.csv</a></footer>
</div>
<script>
function fmtHr(v){if(!v||v<=0)return'0 lig/s';if(v>=1e6)return(v/1e6).toFixed(2)+' M lig/s';if(v>=1e3)return(v/1e3).toFixed(1)+' k lig/s';return Math.round(v)+' lig/s';}
async function load(){
  try{
    const [info,wk]=await Promise.all([fetch('/api/info').then(r=>r.json()),fetch('/api/pool/workers').then(r=>r.json())]);
    document.getElementById('kHeight').textContent='#'+info.height;
    document.getElementById('kNet').textContent=(info.network||'testnet').toUpperCase()+' · Diff '+info.difficulty.toLocaleString('fr-FR');
    const now=Math.floor(Date.now()/1000);
    const active=(wk.workers||[]).filter(w=>(now-w.last_seen)<=120);
    const rep=active.reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    document.getElementById('kHr').textContent=fmtHr(rep);
    document.getElementById('kWorkers').textContent=active.length+' rig(s) actif(s) · '+(info.pool?.total_shares_accepted||0)+' shares';
  }catch(e){}
}
load();setInterval(load,5000);
</script></body></html>"##;

const POOL_HTML: &str = r##"<!doctype html>
<html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Pool Minage Live — CuraHash (CURA)</title>
<style>
:root{--bg:#060a14;--card:#10192d;--line:#1e2c48;--text:#e6edf8;--muted:#8b9dc3;--accent:#22d3ee;--green:#10b981;--amber:#f59e0b}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,sans-serif;background:var(--bg);color:var(--text);line-height:1.5}
a{color:var(--accent);text-decoration:none}
.nav{position:sticky;top:0;z-index:20;display:flex;align-items:center;justify-content:space-between;padding:14px 28px;background:rgba(6,10,20,.9);backdrop-filter:blur(12px);border-bottom:1px solid var(--line)}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;color:#fff}
.brand .dot{width:10px;height:10px;border-radius:50%;background:var(--green);box-shadow:0 0 12px var(--green)}
.links{display:flex;gap:8px;flex-wrap:wrap}
.links a{padding:7px 14px;border-radius:8px;color:var(--muted);font-weight:600;font-size:14px}
.links a:hover,.links a.active{background:rgba(34,211,238,.12);color:#fff}
.links a.cta{background:linear-gradient(135deg,#06b6d4,#10b981);color:#04101d}
.wrap{max-width:1240px;margin:0 auto;padding:28px 20px 64px}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:12px;margin-bottom:20px}
.kpi{background:var(--card);border:1px solid var(--line);border-radius:14px;padding:16px}
.kpi .lbl{font-size:11px;color:var(--muted);text-transform:uppercase;letter-spacing:.05em}
.kpi .val{font-size:22px;font-weight:800;margin-top:4px;color:#fff}
.kpi .sub{font-size:12px;color:var(--accent);margin-top:2px}
.card{background:var(--card);border:1px solid var(--line);border-radius:14px;padding:20px;margin-bottom:18px}
.card h2{margin:0 0 12px;font-size:17px;display:flex;align-items:center;justify-content:space-between;gap:10px}
table{width:100%;border-collapse:collapse;font-size:13px}
th,td{padding:10px 8px;border-bottom:1px solid var(--line);text-align:left;white-space:nowrap}
th{color:var(--muted);font-size:11px;text-transform:uppercase}
.scroll{overflow-x:auto}
.pill{display:inline-block;padding:2px 9px;border-radius:999px;font-size:11px;font-weight:700}
.pill-green{background:rgba(16,185,129,.16);color:#6ee7b7}
.pill-amber{background:rgba(245,158,11,.16);color:#fcd34d}
.row{display:flex;gap:10px;flex-wrap:wrap;align-items:center}
input{flex:1;min-width:260px;padding:10px 12px;border-radius:10px;border:1px solid var(--line);background:#070c18;color:#fff;font-family:ui-monospace,monospace;font-size:13px}
button{padding:10px 16px;border-radius:10px;border:none;background:linear-gradient(135deg,#06b6d4,#10b981);color:#04101d;font-weight:700;cursor:pointer}
button.sec{background:#18243e;color:#e6edf8;border:1px solid var(--line)}
.cmd{background:#070c18;border:1px solid var(--line);border-radius:10px;padding:12px;font-family:ui-monospace,monospace;font-size:12px;color:#a5f3fc;overflow-x:auto;margin-top:8px}
.mono{font-family:ui-monospace,monospace;font-size:12px}
</style></head><body>
<nav class="nav">
  <div class="brand"><span class="dot"></span>CuraHash <span style="color:var(--accent)">POOL</span></div>
  <div class="links">
    <a href="/">Projet</a>
    <a href="/pool" class="active">Pool Minage</a>
    <a href="/explorer">Explorer &amp; Molécules</a>
    <a href="/wallet" class="cta">Web Wallet</a>
  </div>
</nav>
<div class="wrap">
  <div class="kpis">
    <div class="kpi"><div class="lbl">Hashrate GPU Live</div><div class="val" id="pRepHr">--</div><div class="sub" id="pVerHr">Vérifié: --</div></div>
    <div class="kpi"><div class="lbl">Workers Actifs</div><div class="val" id="pWorkers">--</div><div class="sub" id="pMode">Mode --</div></div>
    <div class="kpi"><div class="lbl">Bloc Actuel</div><div class="val" id="pHeight">--</div><div class="sub" id="pDiff">Diff --</div></div>
    <div class="kpi"><div class="lbl">Shares Acceptés</div><div class="val" id="pShares">--</div><div class="sub" id="pWin">Fenêtre PPLNS --</div></div>
    <div class="kpi"><div class="lbl">Frais Pool</div><div class="val" id="pFee">--</div><div class="sub">Récompense 10 CURA/bloc</div></div>
  </div>

  <div class="card">
    <h2><span>Workers &amp; Hashrate Live</span><span style="font-size:12px;color:var(--muted)" id="lastUpd">Actualisation 5 s</span></h2>
    <div class="scroll">
      <table>
        <thead><tr><th>Worker</th><th>Statut</th><th>GPU Reporté</th><th>Vérifié Pool</th><th>VarDiff</th><th>Shares (OK / Rej)</th><th>Meilleure Affinité</th><th>Vu</th></tr></thead>
        <tbody id="wkBody"><tr><td colspan="8" style="color:var(--muted)">Chargement...</td></tr></tbody>
      </table>
    </div>
  </div>

  <div class="card">
    <h2><span>Suivi Mineur &amp; Récompense Testnet → Mainnet (1 % plafonné)</span></h2>
    <div class="row">
      <input id="addrIn" placeholder="Colle ton adresse cura1... (crée-la en 1 clic dans /wallet)">
      <button onclick="lookupMiner()">Voir mes stats</button>
    </div>
    <div id="minerRes" style="margin-top:12px;font-size:13px;color:var(--muted)">Entre ton adresse <code>cura1...</code> pour voir ton solde Testnet, tes shares PPLNS et ton estimation d'airdrop Genesis Mainnet (1 % = 210 000 CURA max).</div>
  </div>

  <div class="card">
    <h2><span>Connecter un Mineur (NVIDIA / AMD / Intel + CPU)</span><div class="row"><button class="sec" onclick="setOs('linux')">Linux</button><button class="sec" onclick="setOs('win')">Windows</button><button onclick="copyCmd()">Copier</button></div></h2>
    <div class="cmd" id="minerCmd"></div>
  </div>

  <div class="card">
    <h2><span>Derniers Blocs Trouvés</span><a href="/explorer" style="font-size:12px">Voir tout l'Explorer →</a></h2>
    <div class="scroll">
      <table>
        <thead><tr><th>Bloc</th><th>Cible PDB</th><th>Affinité</th><th>Récompense</th><th>Mineur</th><th>Molécule SMILES</th></tr></thead>
        <tbody id="blkBody"></tbody>
      </table>
    </div>
  </div>
</div>
<script>
function esc(s){return String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));}
function fmtHr(v){if(!v||v<=0)return'0 lig/s';if(v>=1e6)return(v/1e6).toFixed(2)+' M lig/s';if(v>=1e3)return(v/1e3).toFixed(1)+' k lig/s';return Math.round(v)+' lig/s';}
function ago(ts){const d=Math.max(0,Math.floor(Date.now()/1000)-ts);if(d<60)return d+' s';if(d<3600)return Math.floor(d/60)+' min';return Math.floor(d/3600)+' h';}
let curOs='linux';
function setOs(os){
  curOs=os;
  const host=location.origin;
  const bin=os==='win'?'cura-miner.exe':'./cura-miner';
  document.getElementById('minerCmd').textContent=`${bin} --node ${host} --address TON_ADRESSE_CURA1 --worker rig1 --backend opencl --devices all`;
}
function copyCmd(){navigator.clipboard.writeText(document.getElementById('minerCmd').textContent);}
setOs('linux');

async function lookupMiner(){
  const a=document.getElementById('addrIn').value.trim();
  if(!a)return;
  const [acc,pm]=await Promise.all([
    fetch('/api/account/'+encodeURIComponent(a)).then(r=>r.json()),
    fetch('/api/pool/miner/'+encodeURIComponent(a)).then(r=>r.json()).catch(()=>({}))
  ]);
  document.getElementById('minerRes').innerHTML=
    `<div class="kpis" style="margin:8px 0 0">
      <div class="kpi"><div class="lbl">Solde Testnet</div><div class="val">${Number(acc.balance_cura||0).toFixed(4)} tCURA</div><div class="sub">Nonce: ${acc.nonce||0}</div></div>
      <div class="kpi"><div class="lbl">Part Testnet</div><div class="val">${Number(acc.testnet_share_pct||0).toFixed(2)} %</div><div class="sub">Plafond 15 % / adresse</div></div>
      <div class="kpi"><div class="lbl">Airdrop Mainnet Estimé</div><div class="val" style="color:#6ee7b7">${Number(acc.est_mainnet_reward_cura||0).toFixed(2)} CURA</div><div class="sub">Pool 1 % (210 000 CURA max)</div></div>
      <div class="kpi"><div class="lbl">Shares Fenêtre PPLNS</div><div class="val">${pm.shares_in_window||0}</div><div class="sub">Poids: ${Number(pm.pplns_share_pct||0).toFixed(2)} %</div></div>
    </div>`;
}

async function refresh(){
  try{
    const [info,wk,blks]=await Promise.all([
      fetch('/api/info').then(r=>r.json()),
      fetch('/api/pool/workers').then(r=>r.json()),
      fetch('/api/blocks').then(r=>r.json())
    ]);
    const now=Math.floor(Date.now()/1000);
    const ws=(wk.workers||[]).sort((a,b)=>b.last_seen-a.last_seen);
    const active=ws.filter(w=>(now-w.last_seen)<=120);
    const repTot=active.reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    const verTot=active.reduce((s,w)=>s+(w.est_hashrate_lps||0),0);
    document.getElementById('pRepHr').textContent=fmtHr(repTot);
    document.getElementById('pVerHr').textContent='Vérifié pool: '+fmtHr(verTot);
    document.getElementById('pWorkers').textContent=active.length+' / '+ws.length;
    document.getElementById('pMode').textContent='Mode '+(info.pool?.mode||'pplns').toUpperCase();
    document.getElementById('pHeight').textContent='#'+info.height;
    document.getElementById('pDiff').textContent='Diff '+Number(info.difficulty||0).toLocaleString('fr-FR');
    document.getElementById('pShares').textContent=Number(info.pool?.total_shares_accepted||0).toLocaleString('fr-FR');
    document.getElementById('pWin').textContent='Fenêtre PPLNS '+(info.pool?.pplns_window||0);
    document.getElementById('pFee').textContent=((info.pool?.fee_bps||0)/100).toFixed(2)+' %';
    document.getElementById('lastUpd').textContent='MAJ '+new Date().toLocaleTimeString('fr-FR');

    document.getElementById('wkBody').innerHTML=ws.length?ws.map(w=>{
      const on=(now-w.last_seen)<=120;
      return `<tr>
        <td><strong>${esc(w.worker)}</strong><div class="mono" style="color:var(--muted)">${esc(w.address).slice(0,18)}…</div></td>
        <td><span class="pill ${on?'pill-green':'pill-amber'}">${on?'ACTIF':'INACTIF'}</span></td>
        <td style="color:var(--accent);font-weight:700">${on?fmtHr(w.reported_hashrate_lps):'0 lig/s'}</td>
        <td>${on?fmtHr(w.est_hashrate_lps):'0 lig/s'}</td>
        <td class="mono">${Number(w.current_share_diff||0).toLocaleString('fr-FR')}</td>
        <td>${w.shares_accepted||0} / <span style="color:${w.shares_rejected?'#f59e0b':'var(--muted)'}">${w.shares_rejected||0}</span></td>
        <td>${w.best_affinity_mkcal?(w.best_affinity_mkcal/1000).toFixed(3)+' kcal/mol':'--'}</td>
        <td style="color:var(--muted)">il y a ${ago(w.last_seen)}</td>
      </tr>`;
    }).join(''):'<tr><td colspan="8" style="color:var(--muted)">Aucun worker connecté</td></tr>';

    document.getElementById('blkBody').innerHTML=(blks.blocks||[]).slice(0,12).map(b=>`<tr>
      <td><strong>#${b.height}</strong></td>
      <td>${esc(b.target_id)}</td>
      <td style="color:#6ee7b7;font-weight:700">${Number(b.affinity_kcal||0).toFixed(3)}</td>
      <td>${Number(b.reward_cura||10).toFixed(2)} CURA</td>
      <td class="mono">${esc(b.miner).slice(0,16)}…</td>
      <td class="mono" style="max-width:340px;overflow:hidden;text-overflow:ellipsis">${esc(b.formula)}</td>
    </tr>`).join('');
  }catch(e){}
}
refresh();setInterval(refresh,5000);
</script></body></html>"##;

const EXPLORER_HTML: &str = r##"<!doctype html>
<html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Explorer &amp; Molécules — CuraHash (CURA)</title>
<style>
:root{--bg:#060a14;--card:#10192d;--line:#1e2c48;--text:#e6edf8;--muted:#8b9dc3;--accent:#22d3ee;--green:#10b981}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,sans-serif;background:var(--bg);color:var(--text);line-height:1.5}
a{color:var(--accent);text-decoration:none}
.nav{position:sticky;top:0;z-index:20;display:flex;align-items:center;justify-content:space-between;padding:14px 28px;background:rgba(6,10,20,.9);backdrop-filter:blur(12px);border-bottom:1px solid var(--line)}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;color:#fff}
.brand .dot{width:10px;height:10px;border-radius:50%;background:var(--green);box-shadow:0 0 12px var(--green)}
.links{display:flex;gap:8px;flex-wrap:wrap}
.links a{padding:7px 14px;border-radius:8px;color:var(--muted);font-weight:600;font-size:14px}
.links a:hover,.links a.active{background:rgba(34,211,238,.12);color:#fff}
.links a.cta{background:linear-gradient(135deg,#06b6d4,#10b981);color:#04101d}
.wrap{max-width:1240px;margin:0 auto;padding:28px 20px 64px}
.card{background:var(--card);border:1px solid var(--line);border-radius:14px;padding:20px;margin-bottom:18px}
.card h2{margin:0 0 12px;font-size:17px;display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:10px}
.grid3{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:14px;margin-bottom:18px}
.camp{background:#0b1325;border:1px solid var(--line);border-radius:12px;padding:16px}
.camp h3{margin:0 0 6px;font-size:15px;color:#fff}
table{width:100%;border-collapse:collapse;font-size:13px}
th,td{padding:10px 8px;border-bottom:1px solid var(--line);text-align:left}
th{color:var(--muted);font-size:11px;text-transform:uppercase}
.scroll{overflow-x:auto}
.mono{font-family:ui-monospace,monospace;font-size:12px}
.row{display:flex;gap:10px;flex-wrap:wrap}
input{flex:1;min-width:240px;padding:10px 12px;border-radius:10px;border:1px solid var(--line);background:#070c18;color:#fff;font-family:ui-monospace,monospace;font-size:13px}
button,.btn{padding:9px 15px;border-radius:10px;border:none;background:linear-gradient(135deg,#06b6d4,#10b981);color:#04101d;font-weight:700;cursor:pointer;font-size:13px}
.btn.sec{background:#18243e;color:#e6edf8;border:1px solid var(--line)}
</style></head><body>
<nav class="nav">
  <div class="brand"><span class="dot"></span>CuraHash <span style="color:var(--accent)">EXPLORER</span></div>
  <div class="links">
    <a href="/">Projet</a>
    <a href="/pool">Pool Minage</a>
    <a href="/explorer" class="active">Explorer &amp; Molécules</a>
    <a href="/wallet" class="cta">Web Wallet</a>
  </div>
</nav>
<div class="wrap">
  <div class="card">
    <h2><span>Rechercher une adresse <code>cura1...</code></span>
      <div class="row"><a class="btn" href="/api/certified.sdf">Multi-SDF 3D (PyMOL/ChimeraX)</a><a class="btn sec" href="/api/certified/bundle.json">Bundle FAIR JSON + BibTeX</a><a class="btn sec" href="/api/discoveries.csv">Export CSV</a><a class="btn sec" href="/api/testnet/rewards.csv">Snapshot Testnet CSV</a></div>
    </h2>
    <div class="row"><input id="qAddr" placeholder="cura1..."><button onclick="searchAddr()">Rechercher</button></div>
    <div id="addrOut" style="margin-top:10px;font-size:13px;color:var(--muted)"></div>
  </div>

  <div class="grid3" id="campGrid"></div>

  <div class="card" style="border-color:rgba(16,185,129,.45)">
    <h2><span>Molécules Certifiées Labo (AutoDock Vina 1.2.7 + PAINS/Brenk/Veber + Pose 3D .SDF)</span><span style="font-size:12px;color:#6ee7b7" id="certMeta">Chargement...</span></h2>
    <div class="scroll">
      <table>
        <thead><tr><th>Statut</th><th>Cible / PDB</th><th>Vina (kcal/mol)</th><th>QED</th><th>Filtres</th><th>InChIKey</th><th>3D .SDF</th></tr></thead>
        <tbody id="certBody"><tr><td colspan="7" style="color:var(--muted)">Chargement des certifications AutoDock Vina...</td></tr></tbody>
      </table>
    </div>
  </div>

  <div class="card">
    <h2><span>Meilleures Molécules SMILES Découvertes (100 % Open-Source)</span><span style="font-size:12px;color:var(--muted)">Clique sur un SMILES pour copier</span></h2>
    <div class="scroll">
      <table>
        <thead><tr><th>Cible</th><th>Score MolHash</th><th>MW (Da)</th><th>HBD/HBA</th><th>Lipinski</th><th>Scaffold &amp; SMILES</th></tr></thead>
        <tbody id="discBody"></tbody>
      </table>
    </div>
  </div>

  <div class="card">
    <h2><span>Blocs Récents</span></h2>
    <div class="scroll">
      <table>
        <thead><tr><th>Hauteur</th><th>Hash</th><th>Diff</th><th>Tx</th><th>Récompense</th><th>Cible</th><th>Affinité</th></tr></thead>
        <tbody id="blkBody"></tbody>
      </table>
    </div>
  </div>
</div>
<script>
function esc(s){return String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));}
async function searchAddr(){
  const a=document.getElementById('qAddr').value.trim();
  if(!a)return;
  const d=await fetch('/api/account/'+encodeURIComponent(a)).then(r=>r.json());
  document.getElementById('addrOut').innerHTML=`<strong>${esc(d.address)}</strong> — Solde: <strong style="color:#6ee7b7">${Number(d.balance_cura||0).toFixed(6)} CURA</strong> · Nonce: ${d.nonce} · Estimation Genesis Mainnet (1 %): <strong>${Number(d.est_mainnet_reward_cura||0).toFixed(2)} CURA</strong>`;
}
async function load(){
  try{
    const [camps,disc,blks,cert]=await Promise.all([
      fetch('/api/campaigns').then(r=>r.json()),
      fetch('/api/discoveries').then(r=>r.json()),
      fetch('/api/blocks').then(r=>r.json()),
      fetch('/api/certified').then(r=>r.json()).catch(()=>({molecules:[]}))
    ]);
    document.getElementById('certMeta').textContent=(cert.count||0)+' certifiée(s) · Vina '+(cert.vina_version||'1.2.7')+' · RDKit '+(cert.rdkit_version||'');
    document.getElementById('certBody').innerHTML=(cert.molecules||[]).length?(cert.molecules||[]).map(m=>`<tr>
      <td><span style="padding:2px 8px;border-radius:999px;font-size:11px;font-weight:700;background:${m.lab_certified?'rgba(16,185,129,.18)':'rgba(245,158,11,.18)'};color:${m.lab_certified?'#6ee7b7':'#fcd34d'}">${m.lab_certified?'VÉRIFIÉE VINA':'ANALYSÉE'}</span></td>
      <td><strong>${esc(m.target_id)}</strong> (${esc(m.pdb_id)})</td>
      <td style="color:#6ee7b7;font-weight:800">${Number(m.vina_kcal).toFixed(2)}</td>
      <td>${Number(m.qed).toFixed(3)}</td>
      <td style="font-size:11px">${m.pains_clean?'PAINS✓':'PAINS✗'} ${m.brenk_clean?'Brenk✓':'Brenk✗'} ${m.veber?'Veber✓':'Veber✗'}</td>
      <td class="mono">${esc(m.inchikey)}</td>
      <td><a class="btn sec" style="padding:4px 10px;font-size:11px" href="${esc(m.sdf_url)}" download>Télécharger .SDF</a></td>
    </tr>`).join(''):'<tr><td colspan="7" style="color:var(--muted)">En attente de certification Vina...</td></tr>';
    if(false){ const [camps2,disc2,blks2]=await Promise.all([
      fetch('/api/campaigns').then(r=>r.json()),
      fetch('/api/discoveries').then(r=>r.json()),
      fetch('/api/blocks').then(r=>r.json())
    ]); }
    document.getElementById('campGrid').innerHTML=(camps.campaigns||[]).map(c=>`
      <div class="camp">
        <h3>${esc(c.target_id)} — ${esc(c.name)}</h3>
        <div style="font-size:12px;color:var(--muted)">PDB: <strong>${esc(c.pdb)}</strong> · Seuil: ${Number(c.min_affinity_kcal||0).toFixed(2)} kcal/mol</div>
        <div style="margin-top:8px;font-size:13px">Candidats: <strong>${c.candidates_found||0}</strong> · Meilleur: <strong style="color:#6ee7b7">${Number(c.best_affinity_kcal||0).toFixed(3)} kcal/mol</strong></div>
        <div style="font-size:12px;color:var(--muted);margin-top:4px">Votes: ${Number(c.votes_cura||0).toFixed(2)} CURA · Bonus: ${Number(c.bonus_pool_cura||0).toFixed(2)} CURA</div>
      </div>`).join('');
    document.getElementById('discBody').innerHTML=(disc.discoveries||[]).slice(0,25).map(d=>`<tr>
      <td><strong>${esc(d.target_id)}</strong></td>
      <td style="color:#6ee7b7;font-weight:700">${Number(d.affinity_kcal||0).toFixed(3)}</td>
      <td>${d.mw_da||'--'}</td>
      <td>${d.hbd??'-'}/${d.hba??'-'}</td>
      <td>${d.lipinski_pass?'PASS':'--'}</td>
      <td class="mono" style="cursor:pointer" title="Cliquer pour copier" onclick="navigator.clipboard.writeText(this.textContent)">${esc(d.formula)}</td>
    </tr>`).join('');
    document.getElementById('blkBody').innerHTML=(blks.blocks||[]).slice(0,20).map(b=>`<tr>
      <td><strong>#${b.height}</strong></td>
      <td class="mono">${esc(b.hash).slice(0,18)}…</td>
      <td class="mono">${Number(b.difficulty||0).toLocaleString('fr-FR')}</td>
      <td>${b.tx_count||0}</td>
      <td>${Number(b.reward_cura||10).toFixed(2)} CURA</td>
      <td>${esc(b.target_id)}</td>
      <td style="color:#6ee7b7">${Number(b.affinity_kcal||0).toFixed(3)}</td>
    </tr>`).join('');
  }catch(e){}
}
load();setInterval(load,6000);
</script></body></html>"##;

const WALLET_HTML: &str = r##"<!doctype html>
<html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Web Wallet Non-Custodial — CuraHash (CURA)</title>
<style>
:root{--bg:#060a14;--card:#10192d;--line:#1e2c48;--text:#e6edf8;--muted:#8b9dc3;--accent:#22d3ee;--green:#10b981;--amber:#f59e0b;--red:#ef4444}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,sans-serif;background:var(--bg);color:var(--text);line-height:1.5}
a{color:var(--accent);text-decoration:none}
.nav{position:sticky;top:0;z-index:20;display:flex;align-items:center;justify-content:space-between;padding:14px 28px;background:rgba(6,10,20,.9);backdrop-filter:blur(12px);border-bottom:1px solid var(--line)}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;color:#fff}
.brand .dot{width:10px;height:10px;border-radius:50%;background:var(--green);box-shadow:0 0 12px var(--green)}
.links{display:flex;gap:8px;flex-wrap:wrap}
.links a{padding:7px 14px;border-radius:8px;color:var(--muted);font-weight:600;font-size:14px}
.links a:hover,.links a.active{background:rgba(34,211,238,.12);color:#fff}
.links a.cta{background:linear-gradient(135deg,#06b6d4,#10b981);color:#04101d}
.wrap{max-width:980px;margin:0 auto;padding:28px 20px 64px}
.warn{background:rgba(16,185,129,.1);border:1px solid rgba(16,185,129,.35);color:#a7f3d0;padding:12px 16px;border-radius:12px;font-size:13px;margin-bottom:18px}
.card{background:var(--card);border:1px solid var(--line);border-radius:14px;padding:22px;margin-bottom:18px}
.card h2{margin:0 0 12px;font-size:17px}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:14px}
label{display:block;font-size:12px;color:var(--muted);margin:10px 0 4px}
input,select{width:100%;padding:10px 12px;border-radius:10px;border:1px solid var(--line);background:#070c18;color:#fff;font-family:ui-monospace,monospace;font-size:13px}
.row{display:flex;gap:10px;flex-wrap:wrap;margin-top:12px}
button{padding:10px 16px;border-radius:10px;border:none;background:linear-gradient(135deg,#06b6d4,#10b981);color:#04101d;font-weight:700;cursor:pointer;font-size:13px}
button.sec{background:#18243e;color:#e6edf8;border:1px solid var(--line)}
.box{background:#070c18;border:1px solid var(--line);border-radius:10px;padding:12px;font-family:ui-monospace,monospace;font-size:12px;word-break:break-all;color:#a5f3fc;margin-top:8px}
.msg{margin-top:10px;font-size:13px}
</style></head><body>
<nav class="nav">
  <div class="brand"><span class="dot"></span>CuraHash <span style="color:var(--accent)">WEB WALLET</span></div>
  <div class="links">
    <a href="/">Projet</a>
    <a href="/pool">Pool Minage</a>
    <a href="/explorer">Explorer &amp; Molécules</a>
    <a href="/wallet" class="cta active">Web Wallet</a>
  </div>
</nav>
<div class="wrap">
  <div class="warn"><strong>100 % Non-Custodial (côté navigateur) :</strong> ta clé privée Ed25519 est générée et signée localement via WebCrypto + BLAKE3 + Bech32m. <strong>Aucune clé privée ne quitte jamais ton navigateur.</strong> Sauvegarde ton fichier keystore chiffré avant de fermer l'onglet.</div>

  <div class="card">
    <h2>1. Créer ou Importer un Wallet CuraHash</h2>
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
        <div class="box">Airdrop Mainnet estimé (1 % Testnet):<br><strong id="wAir" style="color:#fcd34d">0.00 CURA</strong> (<span id="wPct">0.00</span> %)</div>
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

async function loadKeyPair(kp){
  const rawPub=new Uint8Array(await crypto.subtle.exportKey('raw',kp.publicKey));
  const addr=b32EncodeBech32m('cura',blake3(rawPub).slice(0,20));
  W={keyPair:kp,pubHex:toHex(rawPub),address:addr,nonce:0,chainId:2};
  document.getElementById('wAddr').textContent=addr;
  document.getElementById('walletBox').style.display='block';
  document.getElementById('sendCard').style.display='block';
  document.getElementById('voteCard').style.display='block';
  document.getElementById('labCard').style.display='block';
  await refreshBal();
}

async function createWallet(){
  try{
    const kp=await crypto.subtle.generateKey('Ed25519',true,['sign','verify']);
    await loadKeyPair(kp);
    document.getElementById('wMsg').innerHTML='<span style="color:#6ee7b7">Nouveau wallet Ed25519 généré localement ! Pense à exporter ton Keystore chiffré.</span>';
  }catch(e){
    document.getElementById('wMsg').innerHTML='<span style="color:#ef4444">Ton navigateur ne supporte pas WebCrypto Ed25519 (utilise Chrome/Edge/Firefox récent ou cura-wallet CLI).</span>';
  }
}

async function refreshBal(){
  if(!W)return;
  const d=await fetch('/api/account/'+encodeURIComponent(W.address)).then(r=>r.json());
  W.nonce=d.nonce||0; W.chainId=d.chain_id||2;
  document.getElementById('wBal').textContent=Number(d.balance_cura||0).toFixed(8)+' CURA';
  document.getElementById('wNonce').textContent=W.nonce;
  document.getElementById('wChain').textContent=W.chainId;
  document.getElementById('wAir').textContent=Number(d.est_mainnet_reward_cura||0).toFixed(2)+' CURA';
  document.getElementById('wPct').textContent=Number(d.testnet_share_pct||0).toFixed(2);
}

async function exportKeystore(){
  if(!W)return;
  const pw=prompt('Choisis un mot de passe (>= 8 caractères) pour chiffrer ton Keystore :');
  if(!pw||pw.length<8){alert('Mot de passe trop court (8 caractères min).');return;}
  const pkcs8=new Uint8Array(await crypto.subtle.exportKey('pkcs8',W.keyPair.privateKey));
  const salt=crypto.getRandomValues(new Uint8Array(16));
  const iv=crypto.getRandomValues(new Uint8Array(12));
  const baseKey=await crypto.subtle.importKey('raw',new TextEncoder().encode(pw),'PBKDF2',false,['deriveKey']);
  const aesKey=await crypto.subtle.deriveKey({name:'PBKDF2',salt,iterations:200000,hash:'SHA-256'},baseKey,{name:'AES-GCM',length:256},false,['encrypt']);
  const ct=new Uint8Array(await crypto.subtle.encrypt({name:'AES-GCM',iv},aesKey,pkcs8));
  const blob=new Blob([JSON.stringify({version:1,address:W.address,pubkey_hex:W.pubHex,kdf:'pbkdf2-sha256-200k',salt_hex:toHex(salt),iv_hex:toHex(iv),ct_hex:toHex(ct)},null,2)],{type:'application/json'});
  const a=document.createElement('a');a.href=URL.createObjectURL(blob);a.download=`curahash_wallet_${W.address.slice(0,12)}.json`;a.click();
}

function fromHex(h){const o=new Uint8Array(h.length/2);for(let i=0;i<o.length;i++)o[i]=parseInt(h.slice(i*2,i*2+2),16);return o;}
async function importKeystore(ev){
  const f=ev.target.files[0];if(!f)return;
  try{
    const ks=JSON.parse(await f.text());
    const pw=prompt('Mot de passe du Keystore :');if(!pw)return;
    const baseKey=await crypto.subtle.importKey('raw',new TextEncoder().encode(pw),'PBKDF2',false,['deriveKey']);
    const aesKey=await crypto.subtle.deriveKey({name:'PBKDF2',salt:fromHex(ks.salt_hex),iterations:200000,hash:'SHA-256'},baseKey,{name:'AES-GCM',length:256},false,['decrypt']);
    const pkcs8=await crypto.subtle.decrypt({name:'AES-GCM',iv:fromHex(ks.iv_hex)},aesKey,fromHex(ks.ct_hex));
    const priv=await crypto.subtle.importKey('pkcs8',pkcs8,'Ed25519',true,['sign']);
    const pub=await crypto.subtle.importKey('raw',fromHex(ks.pubkey_hex),'Ed25519',true,['verify']);
    await loadKeyPair({privateKey:priv,publicKey:pub});
    document.getElementById('wMsg').innerHTML='<span style="color:#6ee7b7">Keystore déchiffré localement avec succès !</span>';
  }catch(e){
    document.getElementById('wMsg').innerHTML='<span style="color:#ef4444">Erreur de déchiffrement (mot de passe ou fichier invalide).</span>';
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
  if(r.error){msgEl.innerHTML='<span style="color:#ef4444">Rejeté: '+r.error+'</span>';}
  else{msgEl.innerHTML='<span style="color:#6ee7b7">Transaction signée et diffusée ! txid='+r.result.txid+'</span>';setTimeout(refreshBal,3000);}
}

async function sendTransfer(){
  const to=document.getElementById('toAddr').value.trim();
  const amt=Math.round(Number(document.getElementById('sendAmt').value)*1e8);
  const fee=document.getElementById('sendFee').value;
  await signAndBroadcast({Transfer:{to,amount_mol:amt}},fee,document.getElementById('sendMsg'));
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
</script></body></html>"##;
