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
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CuraHash (CURA) — Minage utile pour la recherche médicale</title>
<style>
:root{
  --bg:#0b1120; --surface:#111a2e; --surface2:#16223a; --border:#233252;
  --text:#f1f5f9; --muted:#94a3b8; --accent:#10b981; --accent-h:#059669;
  --blue:#38bdf8; --amber:#f59e0b; --red:#ef4444; --radius:14px;
}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.55;background:var(--bg);color:var(--text)}
a{color:var(--blue);text-decoration:none}
a:hover{text-decoration:underline}
.wrap{max-width:1160px;margin:0 auto;padding:0 20px 64px}
header{position:sticky;top:0;z-index:20;background:rgba(11,17,32,.92);backdrop-filter:blur(10px);border-bottom:1px solid var(--border)}
.nav{max-width:1160px;margin:0 auto;padding:14px 20px;display:flex;align-items:center;justify-content:space-between;gap:16px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;color:var(--text)}
.brand .dot{width:10px;height:10px;border-radius:50%;background:var(--accent);box-shadow:0 0 10px var(--accent)}
.brand small{font-weight:600;font-size:12px;color:var(--accent);background:rgba(16,185,129,.12);border:1px solid rgba(16,185,129,.3);padding:2px 8px;border-radius:999px}
.links{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px;transition:.15s}
.links a:hover,.links a.active{color:var(--text);background:var(--surface2);text-decoration:none}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;padding:11px 18px;border-radius:10px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid transparent;transition:.15s;text-decoration:none}
.btn-primary{background:var(--accent);color:#042015}
.btn-primary:hover{background:#34d399;text-decoration:none}
.btn-sec{background:var(--surface2);color:var(--text);border-color:var(--border)}
.btn-sec:hover{border-color:var(--blue);text-decoration:none}
.btn-sm{padding:6px 12px;font-size:13px;border-radius:8px}
.hero{padding:48px 0 28px;max-width:780px}
.status-pill{display:inline-flex;align-items:center;gap:8px;font-size:13px;font-weight:600;color:#6ee7b7;background:rgba(16,185,129,.1);border:1px solid rgba(16,185,129,.3);padding:5px 12px;border-radius:999px;margin-bottom:16px}
.status-pill .live{width:8px;height:8px;border-radius:50%;background:#10b981}
h1{margin:0 0 12px;font-size:clamp(28px,4vw,42px);line-height:1.15;letter-spacing:-.02em}
.lead{margin:0 0 24px;font-size:17px;color:var(--muted)}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:14px;margin:24px 0}
.kpi{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:18px 20px}
.kpi .lbl{font-size:13px;color:var(--muted);font-weight:600;margin-bottom:6px}
.kpi .val{font-size:28px;font-weight:800;letter-spacing:-.02em;color:var(--text)}
.kpi .sub{font-size:12px;color:var(--muted);margin-top:4px}
.grid3{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:16px;margin:24px 0}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(340px,1fr));gap:16px;margin:24px 0}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:22px 24px;margin-bottom:18px}
.card h2{margin:0 0 10px;font-size:19px;display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
.card h3{margin:0 0 8px;font-size:16px}
.muted{color:var(--muted)}
.small{font-size:13px}
.err-banner{display:none;background:rgba(239,68,68,.12);border:1px solid rgba(239,68,68,.4);color:#fca5a5;padding:12px 16px;border-radius:10px;margin:16px 0;font-size:14px}
.tbl-wrap{overflow-x:auto;margin-top:10px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:600;font-size:12px;text-transform:uppercase;letter-spacing:.04em;padding:10px 12px;border-bottom:1px solid var(--border)}
td{padding:12px;border-bottom:1px solid rgba(35,50,82,.55);vertical-align:middle}
tr:last-child td{border-bottom:none}
.pill{display:inline-flex;align-items:center;gap:6px;padding:3px 10px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.14);color:#6ee7b7}
.pill-r{background:rgba(239,68,68,.14);color:#fca5a5}
.pill-b{background:rgba(56,189,248,.14);color:#7dd3fc}
.pill-a{background:rgba(245,158,11,.14);color:#fcd34d}
.sdot{width:8px;height:8px;border-radius:50%;display:inline-block}
.sdot-g{background:#10b981}
.sdot-r{background:#ef4444}
.input-row{display:flex;gap:10px;flex-wrap:wrap;margin-top:10px}
input[type=text]{flex:1;min-width:240px;background:var(--bg);border:1px solid var(--border);color:var(--text);padding:11px 14px;border-radius:10px;font-size:14px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
input[type=text]:focus{outline:none;border-color:var(--accent)}
.cmd-box{background:#070c17;border:1px solid var(--border);border-radius:10px;padding:14px 16px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;color:#e2e8f0;overflow-x:auto;margin:10px 0;white-space:pre-wrap;word-break:break-all}
.tabs{display:flex;gap:8px;margin:10px 0}
.tab{background:var(--bg);border:1px solid var(--border);color:var(--muted);padding:7px 14px;border-radius:8px;cursor:pointer;font-weight:600;font-size:13px}
.tab.active{background:var(--surface2);color:var(--text);border-color:var(--accent)}
.smiles{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:#cbd5e1;background:var(--bg);padding:4px 8px;border-radius:6px;cursor:pointer;display:inline-block;max-width:280px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;vertical-align:middle}
.smiles:hover{border:1px solid var(--blue)}
details{margin-top:14px;background:var(--bg);border:1px solid var(--border);border-radius:10px;padding:12px 16px}
summary{cursor:pointer;font-weight:700;font-size:14px;color:var(--blue)}
footer{margin-top:40px;padding-top:20px;border-top:1px solid var(--border);color:var(--muted);font-size:13px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:12px}
</style>
</head>
<body>
<header><nav class="nav">
  <a class="brand" href="/"><span class="dot"></span>CuraHash <small>Testnet</small></a>
  <div class="links">
    <a class="active" href="/">Accueil</a>
    <a href="/pool">Pool de Minage</a>
    <a href="/explorer">Explorer &amp; Molécules</a>
    <a href="/wallet">Web Wallet</a>
  </div>
</nav></header>

<div class="wrap">
  <div id="errBox" class="err-banner">Nœud temporairement injoignable — nouvelle tentative automatique dans 5 s…</div>

  <section class="hero">
    <div class="status-pill"><span class="live"></span>Réseau de test ouvert · Jetons de test (tCURA)</div>
    <h1>Mine du CURA en aidant à découvrir de nouveaux médicaments.</h1>
    <p class="lead">Au lieu de gaspiller l'électricité dans des calculs inutiles, tes cartes graphiques testent de vraies molécules contre des bactéries résistantes (tuberculose, staphylocoque, paludisme) et publient les meilleurs candidats en accès libre pour les laboratoires et universités.</p>
    <div style="display:flex;gap:12px;flex-wrap:wrap">
      <a class="btn btn-primary" href="/pool">Commencer à miner</a>
      <a class="btn btn-sec" href="/explorer">Voir les molécules trouvées</a>
    </div>
  </section>

  <div class="kpis">
    <div class="kpi"><div class="lbl">Vitesse du réseau</div><div class="val" id="kHash">--</div><div class="sub">Molécules testées par seconde</div></div>
    <div class="kpi"><div class="lbl">Récompense par bloc</div><div class="val">10 tCURA</div><div class="sub">1 bloc toutes les ~60 s (Testnet)</div></div>
    <div class="kpi"><div class="lbl">Molécules certifiées Labo</div><div class="val" id="kCert">--</div><div class="sub">Vérifiées en 3D (fichiers .SDF)</div></div>
    <div class="kpi"><div class="lbl">Catalogue chimique</div><div class="val">1 048 576</div><div class="sub">Molécules valides à tester</div></div>
  </div>

  <div class="grid3">
    <div class="card">
      <h3>1. Je veux miner</h3>
      <p class="muted">Compatible NVIDIA, AMD, Intel et CPU. Un seul programme, chaque carte tourne indépendamment sans attendre les autres. Paiement direct sur le nœud en Solo ou PPLNS.</p>
      <a class="btn btn-sec" href="/pool">Ouvrir la Pool &rarr;</a>
    </div>
    <div class="card">
      <h3>2. Je veux analyser les molécules</h3>
      <p class="muted">Laboratoires, universités et étudiants : téléchargez gratuitement les poses 3D (.SDF pour PyMOL / ChimeraX), les fiches FAIR + BibTeX et les liens PubChem / ZINC20.</p>
      <a class="btn btn-sec" href="/explorer">Ouvrir l'Explorer &rarr;</a>
    </div>
    <div class="card">
      <h3>3. Je veux soumettre une cible</h3>
      <p class="muted">Un laboratoire peut soumettre sa propre protéine (PDB) contre un dépôt en CURA (50 % brûlés + 50 % bonus mineurs), avec option d'embargo confidentiel.</p>
      <a class="btn btn-sec" href="/wallet">Ouvrir le Web Wallet &rarr;</a>
    </div>
  </div>

  <div class="card">
    <h2><span>Preuve scientifique indépendante</span><span class="pill pill-g">Vérifié par AutoDock Vina 1.2.7</span></h2>
    <p class="muted">Chaque candidat trouvé par les mineurs est re-testé en 3D par un logiciel indépendant (AutoDock Vina) sur de vraies protéines expérimentales (RCSB PDB). <strong>Plus le score en kcal/mol est négatif, plus la molécule s'attache fort à la cible.</strong></p>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Groupe comparé</th><th>Score moyen (kcal/mol)</th><th>Meilleur score</th><th>Propreté chimique</th></tr></thead>
        <tbody>
          <tr><td><strong>Molécules trouvées par CuraHash (n=15)</strong></td><td><span class="pill pill-g">-7,13 kcal/mol</span></td><td><strong>-8,49 kcal/mol</strong></td><td>14/15 propres</td></tr>
          <tr><td>Antibiotiques cliniques connus (n=6)</td><td><span class="pill pill-b">-6,11 kcal/mol</span></td><td>-7,64 kcal/mol</td><td>6/6 propres</td></tr>
          <tr><td>Témoins négatifs / molécules inactives (n=6)</td><td><span class="pill pill-a">-2,81 kcal/mol</span></td><td>-3,11 kcal/mol</td><td>6/6 propres</td></tr>
        </tbody>
      </table>
    </div>
    <div style="margin-top:14px;padding:12px 16px;background:rgba(16,185,129,.08);border:1px solid rgba(16,185,129,.25);border-radius:10px;font-size:14px">
      <strong>Contrôle qualité ChEMBL (EMBL-EBI) :</strong> sur la protéine tuberculose <code>4TZK</code>, notre pipeline classe <strong>8/8 vrais inhibiteurs actifs (IC50 &le; 500 nM)</strong> devant <strong>8/8 médicaments témoins</strong> — <strong>ROC-AUC = 1,000</strong> (séparation parfaite).
    </div>
    <details>
      <summary>Détails techniques &amp; transparence scientifique</summary>
      <p class="small muted" style="margin:10px 0 0">
        • <strong>Moteur PoUW :</strong> MolHash-V1 (calcul 100 % entier bit-à-bit GPU/CPU, vérifiable en &lt; 1 ms).<br>
        • <strong>Validation secondaire :</strong> RDKit (Lipinski, Veber, QED, PAINS, Brenk) + AutoDock Vina 1.2.7 + recherche d'analogues PubChem &amp; ZINC20.<br>
        • <strong>5 protéines prioritaires OMS vérifiées (SHA256) :</strong> MRSA (<code>1VQQ</code>), Tuberculose MDR-TB (<code>4TZK</code>), Paludisme (<code>3QGT</code>), <em>A. baumannii</em> (<code>3UE3</code>) et <em>P. aeruginosa</em> (<code>3UHM</code>).<br>
        • <strong>Honnêteté médicale :</strong> le docking informatique sélectionne des candidats prometteurs ; seule l'expérimentation en laboratoire (<em>in vitro</em>) prouve un médicament.<br>
        • <strong>Programme Testeurs :</strong> 1 % plafonné (210 000 CURA max, limite 15 %/adresse) réservé au lancement Mainnet pour les testeurs du Testnet, 99 % Fair Launch.
      </p>
    </details>
  </div>

  <footer>
    <span>CuraHash — Open-Source (MIT) · Standard FAIR</span>
    <span><a href="/api/info">API Info</a> · <a href="/api/certified.sdf">Pack 3D .SDF</a> · <a href="/api/certified/bundle.json">Bundle FAIR JSON</a></span>
  </footer>
</div>
<script>
function fmtRate(n){if(!n||n<=0)return '0 mol/s';if(n>=1e6)return (n/1e6).toFixed(2)+' M mol/s';if(n>=1e3)return (n/1e3).toFixed(1)+' k mol/s';return Math.round(n)+' mol/s';}
async function load(){
  try{
    const [info, pool, wk, cert] = await Promise.all([
      fetch('/api/info').then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch('/api/pool/stats').then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch('/api/pool/workers').then(r=>r.ok?r.json():{workers:[]}).catch(()=>({workers:[]})),
      fetch('/api/certified').then(r=>r.ok?r.json():{count:0}).catch(()=>({count:0}))
    ]);
    document.getElementById('errBox').style.display='none';
    const now=Date.now()/1000;
    const repSum=(wk.workers||[]).filter(w=>(now-(w.last_seen||0))<180).reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    const rate = repSum || pool.est_pool_hashrate_lps || 0;
    document.getElementById('kHash').textContent = fmtRate(rate);
    document.getElementById('kCert').textContent = (cert.lab_certified ?? cert.count ?? 0) + ' / ' + (cert.count ?? 0);
  }catch(e){
    document.getElementById('errBox').style.display='block';
  }
}
load(); setInterval(load, 5000);
</script>
</body></html>"##;

const POOL_HTML: &str = r##"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Pool de Minage — CuraHash (CURA)</title>
<style>
:root{
  --bg:#0b1120; --surface:#111a2e; --surface2:#16223a; --border:#233252;
  --text:#f1f5f9; --muted:#94a3b8; --accent:#10b981; --accent-h:#059669;
  --blue:#38bdf8; --amber:#f59e0b; --red:#ef4444; --radius:14px;
}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.55;background:var(--bg);color:var(--text)}
a{color:var(--blue);text-decoration:none}
a:hover{text-decoration:underline}
.wrap{max-width:1160px;margin:0 auto;padding:0 20px 64px}
header{position:sticky;top:0;z-index:20;background:rgba(11,17,32,.92);backdrop-filter:blur(10px);border-bottom:1px solid var(--border)}
.nav{max-width:1160px;margin:0 auto;padding:14px 20px;display:flex;align-items:center;justify-content:space-between;gap:16px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;color:var(--text)}
.brand .dot{width:10px;height:10px;border-radius:50%;background:var(--accent);box-shadow:0 0 10px var(--accent)}
.brand small{font-weight:600;font-size:12px;color:var(--accent);background:rgba(16,185,129,.12);border:1px solid rgba(16,185,129,.3);padding:2px 8px;border-radius:999px}
.links{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px;transition:.15s}
.links a:hover,.links a.active{color:var(--text);background:var(--surface2);text-decoration:none}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;padding:11px 18px;border-radius:10px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid transparent;transition:.15s;text-decoration:none}
.btn-primary{background:var(--accent);color:#042015}
.btn-primary:hover{background:#34d399;text-decoration:none}
.btn-sec{background:var(--surface2);color:var(--text);border-color:var(--border)}
.btn-sec:hover{border-color:var(--blue);text-decoration:none}
.btn-sm{padding:6px 12px;font-size:13px;border-radius:8px}
.hero{padding:48px 0 28px;max-width:780px}
.status-pill{display:inline-flex;align-items:center;gap:8px;font-size:13px;font-weight:600;color:#6ee7b7;background:rgba(16,185,129,.1);border:1px solid rgba(16,185,129,.3);padding:5px 12px;border-radius:999px;margin-bottom:16px}
.status-pill .live{width:8px;height:8px;border-radius:50%;background:#10b981}
h1{margin:0 0 12px;font-size:clamp(28px,4vw,42px);line-height:1.15;letter-spacing:-.02em}
.lead{margin:0 0 24px;font-size:17px;color:var(--muted)}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:14px;margin:24px 0}
.kpi{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:18px 20px}
.kpi .lbl{font-size:13px;color:var(--muted);font-weight:600;margin-bottom:6px}
.kpi .val{font-size:28px;font-weight:800;letter-spacing:-.02em;color:var(--text)}
.kpi .sub{font-size:12px;color:var(--muted);margin-top:4px}
.grid3{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:16px;margin:24px 0}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(340px,1fr));gap:16px;margin:24px 0}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:22px 24px;margin-bottom:18px}
.card h2{margin:0 0 10px;font-size:19px;display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
.card h3{margin:0 0 8px;font-size:16px}
.muted{color:var(--muted)}
.small{font-size:13px}
.err-banner{display:none;background:rgba(239,68,68,.12);border:1px solid rgba(239,68,68,.4);color:#fca5a5;padding:12px 16px;border-radius:10px;margin:16px 0;font-size:14px}
.tbl-wrap{overflow-x:auto;margin-top:10px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:600;font-size:12px;text-transform:uppercase;letter-spacing:.04em;padding:10px 12px;border-bottom:1px solid var(--border)}
td{padding:12px;border-bottom:1px solid rgba(35,50,82,.55);vertical-align:middle}
tr:last-child td{border-bottom:none}
.pill{display:inline-flex;align-items:center;gap:6px;padding:3px 10px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.14);color:#6ee7b7}
.pill-r{background:rgba(239,68,68,.14);color:#fca5a5}
.pill-b{background:rgba(56,189,248,.14);color:#7dd3fc}
.pill-a{background:rgba(245,158,11,.14);color:#fcd34d}
.sdot{width:8px;height:8px;border-radius:50%;display:inline-block}
.sdot-g{background:#10b981}
.sdot-r{background:#ef4444}
.input-row{display:flex;gap:10px;flex-wrap:wrap;margin-top:10px}
input[type=text]{flex:1;min-width:240px;background:var(--bg);border:1px solid var(--border);color:var(--text);padding:11px 14px;border-radius:10px;font-size:14px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
input[type=text]:focus{outline:none;border-color:var(--accent)}
.cmd-box{background:#070c17;border:1px solid var(--border);border-radius:10px;padding:14px 16px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;color:#e2e8f0;overflow-x:auto;margin:10px 0;white-space:pre-wrap;word-break:break-all}
.tabs{display:flex;gap:8px;margin:10px 0}
.tab{background:var(--bg);border:1px solid var(--border);color:var(--muted);padding:7px 14px;border-radius:8px;cursor:pointer;font-weight:600;font-size:13px}
.tab.active{background:var(--surface2);color:var(--text);border-color:var(--accent)}
.smiles{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:#cbd5e1;background:var(--bg);padding:4px 8px;border-radius:6px;cursor:pointer;display:inline-block;max-width:280px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;vertical-align:middle}
.smiles:hover{border:1px solid var(--blue)}
details{margin-top:14px;background:var(--bg);border:1px solid var(--border);border-radius:10px;padding:12px 16px}
summary{cursor:pointer;font-weight:700;font-size:14px;color:var(--blue)}
footer{margin-top:40px;padding-top:20px;border-top:1px solid var(--border);color:var(--muted);font-size:13px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:12px}
</style>
</head>
<body>
<header><nav class="nav">
  <a class="brand" href="/"><span class="dot"></span>CuraHash <small>Pool Live</small></a>
  <div class="links">
    <a href="/">Accueil</a>
    <a class="active" href="/pool">Pool de Minage</a>
    <a href="/explorer">Explorer &amp; Molécules</a>
    <a href="/wallet">Web Wallet</a>
  </div>
</nav></header>

<div class="wrap">
  <div id="errBox" class="err-banner">Nœud injoignable — nouvelle tentative dans 5 s…</div>

  <div style="padding:28px 0 8px;display:flex;justify-content:space-between;align-items:flex-end;flex-wrap:wrap;gap:12px">
    <div>
      <h1 style="margin:0 0 6px;font-size:30px">Pool de Minage Intégrée</h1>
      <p class="muted" style="margin:0">Minage direct sur le nœud sans intermédiaire · Mode <strong id="pMode">PPLNS</strong> · Jetons de test (<code>tCURA</code>)</p>
    </div>
    <a class="btn btn-primary" href="#guide">Comment miner en 2 min</a>
  </div>

  <div class="kpis">
    <div class="kpi"><div class="lbl">Vitesse totale de la Pool</div><div class="val" id="pHash">--</div><div class="sub" id="pHashSub">Vérifiée : --</div></div>
    <div class="kpi"><div class="lbl">Mineurs actifs</div><div class="val" id="pWorkers">--</div><div class="sub" id="pShares">Parts dans la fenêtre : --</div></div>
    <div class="kpi"><div class="lbl">Bloc actuel</div><div class="val" id="pHeight">--</div><div class="sub" id="pDiff">Difficulté : --</div></div>
    <div class="kpi"><div class="lbl">Récompense par bloc</div><div class="val">10 tCURA</div><div class="sub" id="pFee">Frais pool : 1 %</div></div>
  </div>

  <div class="card">
    <h2>Suivre mon adresse de minage</h2>
    <p class="muted small" style="margin:0">Colle ton adresse <code>cura1...</code> pour voir ton solde, tes parts PPLNS et ton estimation de récompense Mainnet.</p>
    <div class="input-row">
      <input type="text" id="addrIn" placeholder="cura1..." autocomplete="off">
      <button class="btn btn-primary" id="btnLookup" type="button">Afficher mes stats</button>
    </div>
    <div id="addrMsg" class="small muted" style="margin-top:10px"></div>
    <div id="addrCards" class="kpis" style="display:none;margin:14px 0 0">
      <div class="kpi"><div class="lbl">Solde confirmé</div><div class="val" id="mBal">--</div><div class="sub">tCURA (Testnet)</div></div>
      <div class="kpi"><div class="lbl">Parts actives (PPLNS)</div><div class="val" id="mShares">--</div><div class="sub" id="mPct">Part de la pool : --</div></div>
      <div class="kpi"><div class="lbl">Blocs trouvés</div><div class="val" id="mBlocks">--</div><div class="sub">Par cette adresse</div></div>
      <div class="kpi"><div class="lbl">Bonus Mainnet estimé</div><div class="val" id="mAirdrop">--</div><div class="sub">Programme Testeurs (1 % max)</div></div>
    </div>
  </div>

  <div class="card">
    <h2><span>Mineurs connectés</span><span class="small muted" id="wCount">Chargement…</span></h2>
    <div class="tbl-wrap">
      <table>
        <thead><tr>
          <th>Worker</th>
          <th>Statut</th>
          <th title="Annoncée = déclarée par le GPU ; Vérifiée = calculée par la pool sur les parts reçues">Vitesse (Annoncée / Vérifiée)</th>
          <th>Parts OK / Rejetées</th>
          <th>Dernière activité</th>
        </tr></thead>
        <tbody id="wBody"><tr><td colspan="5" class="muted">Chargement des mineurs…</td></tr></tbody>
      </table>
    </div>
    <p class="small muted" style="margin:10px 0 0"><strong>Légende :</strong> <em>Annoncée</em> = vitesse mesurée par ton GPU · <em>Vérifiée</em> = vitesse confirmée par les parts (shares) acceptées par la pool. Une part valide prouve que ton GPU travaille.</p>
  </div>

  <div class="card" id="guide">
    <h2>Comment miner en 3 étapes (NVIDIA, AMD, Intel ou CPU)</h2>
    <ol style="margin:8px 0 14px;padding-left:20px;color:var(--muted)">
      <li style="margin-bottom:6px"><strong style="color:var(--text)">Crée ton adresse :</strong> ouvre le <a href="/wallet">Web Wallet</a> (1 clic, 100 % dans ton navigateur) et copie ton adresse <code>cura1...</code>.</li>
      <li style="margin-bottom:6px"><strong style="color:var(--text)">Télécharge le mineur :</strong> <code>cura-miner</code> (un seul binaire OpenCL + CPU, fonctionne sur toutes les cartes).</li>
      <li><strong style="color:var(--text)">Lance la commande ci-dessous</strong> en remplaçant l'adresse par la tienne :</li>
    </ol>
    <div class="tabs">
      <button class="tab active" id="tabLin" type="button">Linux</button>
      <button class="tab" id="tabWin" type="button">Windows</button>
    </div>
    <div class="cmd-box" id="cmdBox">./cura-miner --node https://curahash.94.104.195.130.sslip.io --address TON_ADRESSE_CURA1 --worker mon_pc --backend auto --devices all</div>
    <button class="btn btn-sec btn-sm" id="btnCopy" type="button">Copier la commande</button>
  </div>

  <div class="card">
    <h2>Blocs récents trouvés par la Pool</h2>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Bloc</th><th>Il y a</th><th>Mineur</th><th>Récompense</th><th>Molécule découverte</th></tr></thead>
        <tbody id="bBody"><tr><td colspan="5" class="muted">Chargement des blocs…</td></tr></tbody>
      </table>
    </div>
  </div>

  <footer>
    <span>CuraHash Pool — Nœud égalitaire sans serveur central</span>
    <span><a href="/api/pool/stats">API Stats</a> · <a href="/api/pool/workers">API Workers</a> · <a href="/api/testnet/rewards.csv">Snapshot Testnet CSV</a></span>
  </footer>
</div>
<script>
const esc=s=>String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
function fmtRate(n){if(!n||n<=0)return '0 mol/s';if(n>=1e6)return (n/1e6).toFixed(2)+' M mol/s';if(n>=1e3)return (n/1e3).toFixed(1)+' k mol/s';return Math.round(n)+' mol/s';}
function fmtAgo(ts){if(!ts)return '--';const s=Math.max(0,Math.floor(Date.now()/1000-ts));if(s<60)return s+' s';if(s<3600)return Math.floor(s/60)+' min';if(s<86400)return Math.floor(s/3600)+' h';return Math.floor(s/86400)+' j';}
let osMode='linux';
function updateCmd(){
  const addr=(document.getElementById('addrIn').value.trim()||'TON_ADRESSE_CURA1');
  const bin=osMode==='win'?'cura-miner.exe':'./cura-miner';
  document.getElementById('cmdBox').textContent=`${bin} --node ${location.origin} --address ${addr} --worker mon_pc --backend auto --devices all`;
}
document.getElementById('tabLin').onclick=()=>{osMode='linux';document.getElementById('tabLin').classList.add('active');document.getElementById('tabWin').classList.remove('active');updateCmd();};
document.getElementById('tabWin').onclick=()=>{osMode='win';document.getElementById('tabWin').classList.add('active');document.getElementById('tabLin').classList.remove('active');updateCmd();};
document.getElementById('btnCopy').onclick=()=>{
  navigator.clipboard?.writeText(document.getElementById('cmdBox').textContent);
  const b=document.getElementById('btnCopy');b.textContent='Copié ✓';setTimeout(()=>b.textContent='Copier la commande',1800);
};
async function lookupAddr(){
  const addr=document.getElementById('addrIn').value.trim();
  const msg=document.getElementById('addrMsg');
  const cards=document.getElementById('addrCards');
  updateCmd();
  if(!addr){msg.textContent='Entre une adresse commençant par cura1…';cards.style.display='none';return;}
  if(!addr.startsWith('cura1')||addr.length<20){msg.innerHTML='<span style="color:#fca5a5">Adresse invalide : elle doit commencer par <code>cura1</code>.</span>';cards.style.display='none';return;}
  msg.textContent='Chargement…';
  try{
    const [acc, min, rew] = await Promise.all([
      fetch('/api/account/'+encodeURIComponent(addr)).then(r=>r.ok?r.json():null),
      fetch('/api/pool/miner/'+encodeURIComponent(addr)).then(r=>r.ok?r.json():null),
      fetch('/api/testnet/rewards').then(r=>r.ok?r.json():null).catch(()=>null)
    ]);
    if(!acc && !min){msg.innerHTML='<span style="color:#fca5a5">Adresse introuvable sur le réseau.</span>';cards.style.display='none';return;}
    const bal = acc ? (acc.balance_mol/1e8).toFixed(4) : (min ? (min.confirmed_balance_mol/1e8).toFixed(4) : '0.0000');
    const mw = (min && min.workers) ? min.workers : [];
    const sh = mw.reduce((s,w)=>s+(w.shares_accepted||0),0);
    const mRate = mw.reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    const pct = fmtRate(mRate);
    const blk = mw.length;
    let air = '0.00 CURA';
    if(rew && rew.entries){
      const e = rew.entries.find(x=>x.address===addr);
      if(e) air = Number(e.mainnet_reward_cura||0).toFixed(2)+' CURA';
    }
    document.getElementById('mBal').textContent = bal;
    document.getElementById('mShares').textContent = sh;
    document.getElementById('mPct').textContent = 'Vitesse GPU : '+pct;
    document.getElementById('mBlocks').textContent = blk + ' worker(s)';
    document.getElementById('mAirdrop').textContent = air;
    msg.innerHTML='<span style="color:#6ee7b7">✓ Adresse trouvée</span>';
    cards.style.display='grid';
  }catch(e){
    msg.innerHTML='<span style="color:#fca5a5">Erreur de connexion au nœud. Réessaie dans quelques secondes.</span>';
    cards.style.display='none';
  }
}
document.getElementById('btnLookup').onclick=lookupAddr;
document.getElementById('addrIn').onkeydown=e=>{if(e.key==='Enter')lookupAddr();};

async function refresh(){
  try{
    const [info, stats, wk, blks] = await Promise.all([
      fetch('/api/info').then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch('/api/pool/stats').then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch('/api/pool/workers').then(r=>{if(!r.ok)throw 0;return r.json();}),
      fetch('/api/blocks?limit=12').then(r=>{if(!r.ok)throw 0;return r.json();})
    ]);
    document.getElementById('errBox').style.display='none';
    document.getElementById('pMode').textContent=(stats.mode||'pplns').toUpperCase();
    const now=Date.now()/1000;
    const list=(wk.workers||[]).map(w=>({...w, _active:(now-(w.last_seen||0))<180}));
    const repSum=list.filter(w=>w._active).reduce((s,w)=>s+(w.reported_hashrate_lps||0),0);
    document.getElementById('pHash').textContent=fmtRate(repSum||stats.est_pool_hashrate_lps||0);
    document.getElementById('pHashSub').textContent='Vérifiée pool : '+fmtRate(stats.est_pool_hashrate_lps||0);
    const act=list.filter(w=>w._active).length;
    document.getElementById('pWorkers').textContent=act+' / '+list.length;
    document.getElementById('pShares').textContent='Parts fenêtre : '+(stats.total_shares_window||0)+' / '+(stats.pplns_window||500);
    document.getElementById('pHeight').textContent='#'+(info.height??0);
    document.getElementById('pDiff').textContent='Difficulté : '+(info.difficulty??0).toLocaleString('fr-FR');
    document.getElementById('pFee').textContent='Frais pool : '+((stats.fee_bps||100)/100).toFixed(1)+' %';
    document.getElementById('wCount').textContent=act+' actif(s) sur '+list.length;
    if(!list.length){
      document.getElementById('wBody').innerHTML='<tr><td colspan="5" class="muted">Aucun mineur connecté pour l'instant. Lance cura-miner ci-dessous !</td></tr>';
    }else{
      document.getElementById('wBody').innerHTML=list.map(w=>`<tr>
        <td><strong>${esc(w.worker)}</strong><div class="small muted">${esc((w.address||'').slice(0,18))}…</div></td>
        <td>${w._active?'<span class="pill pill-g"><span class="sdot sdot-g"></span>Actif</span>':'<span class="pill pill-r"><span class="sdot sdot-r"></span>Inactif</span>'}</td>
        <td><strong>${fmtRate(w.reported_hashrate_lps||0)}</strong><div class="small muted">Vérifiée : ${fmtRate(w.est_hashrate_lps||0)}</div></td>
        <td><span style="color:#6ee7b7">${w.shares_accepted||0}</span> / <span style="color:${(w.shares_rejected||0)>0?'#fca5a5':'#94a3b8'}">${w.shares_rejected||0}</span></td>
        <td class="muted">il y a ${fmtAgo(w.last_seen)}</td>
      </tr>`).join('');
    }
    const bs=(blks.blocks||[]).slice(0,10);
    if(!bs.length){
      document.getElementById('bBody').innerHTML='<tr><td colspan="5" class="muted">Aucun bloc miné pour l'instant.</td></tr>';
    }else{
      document.getElementById('bBody').innerHTML=bs.map(b=>`<tr>
        <td><strong>#${b.height}</strong></td>
        <td class="muted">il y a ${fmtAgo(b.timestamp)}</td>
        <td class="small" style="font-family:monospace">${esc((b.miner||'').slice(0,22))}…</td>
        <td><span class="pill pill-g">${Number(b.reward_cura??10).toFixed(1)} tCURA</span></td>
        <td class="small">${esc(b.target_id||'--')} · <strong>${Number(b.affinity_kcal||0).toFixed(2)} kcal/mol</strong></td>
      </tr>`).join('');
    }
  }catch(e){
    document.getElementById('errBox').style.display='block';
  }
}
updateCmd(); refresh(); setInterval(refresh, 5000);
</script>
</body></html>"##;

const EXPLORER_HTML: &str = r##"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Explorer &amp; Molécules — CuraHash (CURA)</title>
<style>
:root{
  --bg:#0b1120; --surface:#111a2e; --surface2:#16223a; --border:#233252;
  --text:#f1f5f9; --muted:#94a3b8; --accent:#10b981; --accent-h:#059669;
  --blue:#38bdf8; --amber:#f59e0b; --red:#ef4444; --radius:14px;
}
*{box-sizing:border-box}
body{margin:0;font-family:Inter,system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;line-height:1.55;background:var(--bg);color:var(--text)}
a{color:var(--blue);text-decoration:none}
a:hover{text-decoration:underline}
.wrap{max-width:1160px;margin:0 auto;padding:0 20px 64px}
header{position:sticky;top:0;z-index:20;background:rgba(11,17,32,.92);backdrop-filter:blur(10px);border-bottom:1px solid var(--border)}
.nav{max-width:1160px;margin:0 auto;padding:14px 20px;display:flex;align-items:center;justify-content:space-between;gap:16px;flex-wrap:wrap}
.brand{display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;color:var(--text)}
.brand .dot{width:10px;height:10px;border-radius:50%;background:var(--accent);box-shadow:0 0 10px var(--accent)}
.brand small{font-weight:600;font-size:12px;color:var(--accent);background:rgba(16,185,129,.12);border:1px solid rgba(16,185,129,.3);padding:2px 8px;border-radius:999px}
.links{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.links a{color:var(--muted);font-weight:600;font-size:14px;padding:8px 13px;border-radius:10px;transition:.15s}
.links a:hover,.links a.active{color:var(--text);background:var(--surface2);text-decoration:none}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;padding:11px 18px;border-radius:10px;font-weight:700;font-size:14px;cursor:pointer;border:1px solid transparent;transition:.15s;text-decoration:none}
.btn-primary{background:var(--accent);color:#042015}
.btn-primary:hover{background:#34d399;text-decoration:none}
.btn-sec{background:var(--surface2);color:var(--text);border-color:var(--border)}
.btn-sec:hover{border-color:var(--blue);text-decoration:none}
.btn-sm{padding:6px 12px;font-size:13px;border-radius:8px}
.hero{padding:48px 0 28px;max-width:780px}
.status-pill{display:inline-flex;align-items:center;gap:8px;font-size:13px;font-weight:600;color:#6ee7b7;background:rgba(16,185,129,.1);border:1px solid rgba(16,185,129,.3);padding:5px 12px;border-radius:999px;margin-bottom:16px}
.status-pill .live{width:8px;height:8px;border-radius:50%;background:#10b981}
h1{margin:0 0 12px;font-size:clamp(28px,4vw,42px);line-height:1.15;letter-spacing:-.02em}
.lead{margin:0 0 24px;font-size:17px;color:var(--muted)}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:14px;margin:24px 0}
.kpi{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:18px 20px}
.kpi .lbl{font-size:13px;color:var(--muted);font-weight:600;margin-bottom:6px}
.kpi .val{font-size:28px;font-weight:800;letter-spacing:-.02em;color:var(--text)}
.kpi .sub{font-size:12px;color:var(--muted);margin-top:4px}
.grid3{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:16px;margin:24px 0}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(340px,1fr));gap:16px;margin:24px 0}
.card{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius);padding:22px 24px;margin-bottom:18px}
.card h2{margin:0 0 10px;font-size:19px;display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
.card h3{margin:0 0 8px;font-size:16px}
.muted{color:var(--muted)}
.small{font-size:13px}
.err-banner{display:none;background:rgba(239,68,68,.12);border:1px solid rgba(239,68,68,.4);color:#fca5a5;padding:12px 16px;border-radius:10px;margin:16px 0;font-size:14px}
.tbl-wrap{overflow-x:auto;margin-top:10px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;color:var(--muted);font-weight:600;font-size:12px;text-transform:uppercase;letter-spacing:.04em;padding:10px 12px;border-bottom:1px solid var(--border)}
td{padding:12px;border-bottom:1px solid rgba(35,50,82,.55);vertical-align:middle}
tr:last-child td{border-bottom:none}
.pill{display:inline-flex;align-items:center;gap:6px;padding:3px 10px;border-radius:999px;font-size:12px;font-weight:700}
.pill-g{background:rgba(16,185,129,.14);color:#6ee7b7}
.pill-r{background:rgba(239,68,68,.14);color:#fca5a5}
.pill-b{background:rgba(56,189,248,.14);color:#7dd3fc}
.pill-a{background:rgba(245,158,11,.14);color:#fcd34d}
.sdot{width:8px;height:8px;border-radius:50%;display:inline-block}
.sdot-g{background:#10b981}
.sdot-r{background:#ef4444}
.input-row{display:flex;gap:10px;flex-wrap:wrap;margin-top:10px}
input[type=text]{flex:1;min-width:240px;background:var(--bg);border:1px solid var(--border);color:var(--text);padding:11px 14px;border-radius:10px;font-size:14px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
input[type=text]:focus{outline:none;border-color:var(--accent)}
.cmd-box{background:#070c17;border:1px solid var(--border);border-radius:10px;padding:14px 16px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;color:#e2e8f0;overflow-x:auto;margin:10px 0;white-space:pre-wrap;word-break:break-all}
.tabs{display:flex;gap:8px;margin:10px 0}
.tab{background:var(--bg);border:1px solid var(--border);color:var(--muted);padding:7px 14px;border-radius:8px;cursor:pointer;font-weight:600;font-size:13px}
.tab.active{background:var(--surface2);color:var(--text);border-color:var(--accent)}
.smiles{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:#cbd5e1;background:var(--bg);padding:4px 8px;border-radius:6px;cursor:pointer;display:inline-block;max-width:280px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;vertical-align:middle}
.smiles:hover{border:1px solid var(--blue)}
details{margin-top:14px;background:var(--bg);border:1px solid var(--border);border-radius:10px;padding:12px 16px}
summary{cursor:pointer;font-weight:700;font-size:14px;color:var(--blue)}
footer{margin-top:40px;padding-top:20px;border-top:1px solid var(--border);color:var(--muted);font-size:13px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:12px}
</style>
</head>
<body>
<header><nav class="nav">
  <a class="brand" href="/"><span class="dot"></span>CuraHash <small>Explorer</small></a>
  <div class="links">
    <a href="/">Accueil</a>
    <a href="/pool">Pool de Minage</a>
    <a class="active" href="/explorer">Explorer &amp; Molécules</a>
    <a href="/wallet">Web Wallet</a>
  </div>
</nav></header>

<div class="wrap">
  <div id="errBox" class="err-banner">Nœud injoignable — nouvelle tentative dans 5 s…</div>

  <div style="padding:28px 0 8px">
    <h1 style="margin:0 0 6px;font-size:30px">Explorer Blockchain &amp; Molécules Certifiées</h1>
    <p class="muted" style="margin:0">Toutes les découvertes scientifiques et transactions sont publiques, vérifiables et téléchargeables librement (Standard FAIR).</p>
  </div>

  <div class="card">
    <h2>Vérifier une adresse</h2>
    <div class="input-row">
      <input type="text" id="addrIn" placeholder="cura1..." autocomplete="off">
      <button class="btn btn-primary" id="btnAddr" type="button">Rechercher</button>
    </div>
    <div id="addrMsg" class="small muted" style="margin-top:8px"></div>
    <div id="addrRes" class="kpis" style="display:none;margin:12px 0 0">
      <div class="kpi"><div class="lbl">Solde confirmé</div><div class="val" id="eBal">--</div><div class="sub">tCURA</div></div>
      <div class="kpi"><div class="lbl">Transactions envoyées</div><div class="val" id="eNonce">--</div><div class="sub">Nonce du compte</div></div>
    </div>
  </div>

  <div class="card">
    <h2>Télécharger les données (Laboratoires, Universités &amp; Écoles)</h2>
    <div class="grid3" style="margin:12px 0 0">
      <div style="background:var(--bg);border:1px solid var(--border);border-radius:10px;padding:14px">
        <div style="font-weight:700;margin-bottom:4px">Pack 3D Multi-SDF</div>
        <div class="small muted" style="margin-bottom:10px">Toutes les poses 3D prêtes à ouvrir dans PyMOL, ChimeraX ou Schrödinger.</div>
        <a class="btn btn-primary btn-sm" href="/api/certified.sdf">Télécharger .SDF</a>
      </div>
      <div style="background:var(--bg);border:1px solid var(--border);border-radius:10px;padding:14px">
        <div style="font-weight:700;margin-bottom:4px">Bundle FAIR JSON + BibTeX</div>
        <div class="small muted" style="margin-bottom:10px">Pour publication scientifique : InChIKey, SHA256 des PDB, benchmark ChEMBL.</div>
        <a class="btn btn-sec btn-sm" href="/api/certified/bundle.json">Télécharger JSON</a>
      </div>
      <div style="background:var(--bg);border:1px solid var(--border);border-radius:10px;padding:14px">
        <div style="font-weight:700;margin-bottom:4px">Tableurs CSV</div>
        <div class="small muted" style="margin-bottom:10px">Toutes les molécules découvertes et le snapshot des récompenses Testnet.</div>
        <div style="display:flex;gap:8px;flex-wrap:wrap">
          <a class="btn btn-sec btn-sm" href="/api/discoveries.csv">Molécules CSV</a>
          <a class="btn btn-sec btn-sm" href="/api/testnet/rewards.csv">Testnet CSV</a>
        </div>
      </div>
    </div>
  </div>

  <div class="card">
    <h2><span>Molécules certifiées par AutoDock Vina 1.2.7</span><span class="pill pill-g" id="certMeta">Chargement…</span></h2>
    <p class="small muted" style="margin:0 0 8px"><strong>Plus le score Vina est négatif, plus la liaison est forte.</strong> Cliquez sur un SMILES pour le copier. Chaque molécule inclut son fichier 3D <code>.SDF</code> et son analogue achetable le plus proche sur PubChem / ZINC20.</p>
    <div class="tbl-wrap">
      <table>
        <thead><tr>
          <th>Statut</th>
          <th>Cible (PDB)</th>
          <th title="Score AutoDock Vina 1.2.7 — plus négatif = meilleure liaison">Score Vina</th>
          <th>Famille &amp; SMILES (clic = copier)</th>
          <th title="Filtres pharmaceutiques : PAINS (faux positifs), Brenk (toxicité), Veber/Lipinski (absorption orale)">Filtres Labo</th>
          <th>Téléchargement &amp; Achat Labo</th>
        </tr></thead>
        <tbody id="certBody"><tr><td colspan="6" class="muted">Chargement des molécules certifiées…</td></tr></tbody>
      </table>
    </div>
  </div>

  <div class="card">
    <h2>Blocs récents de la blockchain</h2>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Bloc</th><th>Il y a</th><th>Cible</th><th>Affinité PoUW</th><th>Transactions</th><th>Hash</th></tr></thead>
        <tbody id="blkBody"><tr><td colspan="6" class="muted">Chargement des blocs…</td></tr></tbody>
      </table>
    </div>
  </div>

  <footer>
    <span>CuraHash Explorer — 100 % open-source &amp; vérifiable</span>
    <span><a href="/api/certified">API Certifiées</a> · <a href="/api/blocks">API Blocs</a></span>
  </footer>
</div>
<script>
const esc=s=>String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
function fmtAgo(ts){if(!ts)return '--';const s=Math.max(0,Math.floor(Date.now()/1000-ts));if(s<60)return s+' s';if(s<3600)return Math.floor(s/60)+' min';if(s<86400)return Math.floor(s/3600)+' h';return Math.floor(s/86400)+' j';}
window.copySmi=(el,s)=>{navigator.clipboard?.writeText(s);const prev=el.textContent;el.textContent='Copié ✓';setTimeout(()=>el.textContent=prev,1200);};

document.getElementById('btnAddr').onclick=async()=>{
  const addr=document.getElementById('addrIn').value.trim();
  const msg=document.getElementById('addrMsg');
  const box=document.getElementById('addrRes');
  if(!addr.startsWith('cura1')||addr.length<20){msg.innerHTML='<span style="color:#fca5a5">Adresse invalide (doit commencer par cura1).</span>';box.style.display='none';return;}
  msg.textContent='Chargement…';
  try{
    const r=await fetch('/api/account/'+encodeURIComponent(addr));
    if(!r.ok){msg.innerHTML='<span style="color:#fca5a5">Adresse introuvable.</span>';box.style.display='none';return;}
    const a=await r.json();
    document.getElementById('eBal').textContent=(a.balance_mol/1e8).toFixed(4);
    document.getElementById('eNonce').textContent=a.nonce??0;
    msg.innerHTML='<span style="color:#6ee7b7">✓ Compte trouvé</span>';
    box.style.display='grid';
  }catch(e){msg.innerHTML='<span style="color:#fca5a5">Nœud injoignable.</span>';box.style.display='none';}
};

async function load(){
  try{
    const [cert, blks] = await Promise.all([
      fetch('/api/certified').then(r=>r.ok?r.json():{count:0,molecules:[]}),
      fetch('/api/blocks?limit=15').then(r=>{if(!r.ok)throw 0;return r.json();})
    ]);
    document.getElementById('errBox').style.display='none';
    const mols=cert.molecules||[];
    document.getElementById('certMeta').textContent=(cert.lab_certified??0)+' certifiées / '+mols.length+' analysées';
    if(!mols.length){
      document.getElementById('certBody').innerHTML='<tr><td colspan="6" class="muted">Aucune molécule certifiée pour l'instant : les mineurs travaillent dessus.</td></tr>';
    }else{
      document.getElementById('certBody').innerHTML=mols.map(m=>{
        const ok=m.lab_certified;
        const badge=ok?'<span class="pill pill-g">✓ Certifiée</span>':'<span class="pill pill-a">Analysée</span>';
        const filt=`${m.pains_clean?'✓':'✗'} PAINS · ${m.brenk_clean?'✓':'✗'} Brenk · ${m.veber_pass?'✓':'✗'} Veber`;
        const pc=m.pubchem_url?`<a class="btn btn-sec btn-sm" target="_blank" rel="noopener" href="${esc(m.pubchem_url)}">PubChem #${m.pubchem_analog_cid}</a>`:'';
        const zn=m.zinc20_search_url?`<a class="btn btn-sec btn-sm" target="_blank" rel="noopener" href="${esc(m.zinc20_search_url)}">ZINC20</a>`:'';
        const nov=m.novel_entity?'<span class="pill pill-b" style="margin-left:6px">Nouvelle</span>':'';
        return `<tr>
          <td>${badge}</td>
          <td><strong>${esc(m.pdb_id)}</strong><div class="small muted">${esc(m.target_id)}</div></td>
          <td><strong style="color:#6ee7b7">${Number(m.vina_kcal).toFixed(2)} kcal/mol</strong><div class="small muted">QED ${Number(m.qed||0).toFixed(2)}</div></td>
          <td><strong>${esc(m.scaffold)}</strong>${nov}<div style="margin-top:4px"><span class="smiles" title="Cliquer pour copier" onclick="copySmi(this,'${esc(m.smiles).replace(/'/g,"\\'")}')">${esc(m.smiles)}</span></div></td>
          <td class="small">${filt}<div class="muted" style="font-family:monospace;font-size:11px">${esc(m.inchikey||'')}</div></td>
          <td><div style="display:flex;gap:6px;flex-wrap:wrap"><a class="btn btn-primary btn-sm" href="${esc(m.sdf_url)}">.SDF 3D</a>${pc}${zn}</div></td>
        </tr>`;
      }).join('');
    }
    const bs=blks.blocks||[];
    if(!bs.length){
      document.getElementById('blkBody').innerHTML='<tr><td colspan="6" class="muted">Aucun bloc pour l'instant.</td></tr>';
    }else{
      document.getElementById('blkBody').innerHTML=bs.map(b=>`<tr>
        <td><strong>#${b.height}</strong></td>
        <td class="muted">il y a ${fmtAgo(b.timestamp)}</td>
        <td>${esc(b.target_id||'--')}</td>
        <td><strong>${Number(b.affinity_kcal||0).toFixed(2)} kcal/mol</strong></td>
        <td>${b.tx_count??0}</td>
        <td class="small muted" style="font-family:monospace">${esc((b.hash||'').slice(0,16))}…</td>
      </tr>`).join('');
    }
  }catch(e){
    document.getElementById('errBox').style.display='block';
  }
}
load(); setInterval(load, 8000);
</script>
</body></html>"##;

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
