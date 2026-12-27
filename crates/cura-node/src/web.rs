//! JSON-RPC API, Pool Operator REST API, and built-in CuraHash Project Website + Live Explorer.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    extract::{Path as AxumPath, State},
    http::header,
    response::{Html, IntoResponse},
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
        .route("/rpc", post(handle_rpc))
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

async fn index_html() -> impl IntoResponse {
    html_with_csp(SITE_HTML)
}

async fn pool_page() -> impl IntoResponse {
    html_with_csp(POOL_HTML)
}

async fn explorer_page() -> impl IntoResponse {
    html_with_csp(EXPLORER_HTML)
}

const SITE_HTML: &str = r#"<!doctype html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CuraHash (CURA) — Blockchain PoUW de Découverte Moléculaire</title>
<style>
:root { --bg:#070b14; --card:#0f172a; --card2:#131d33; --border:#1e293b; --text:#e2e8f0; --muted:#94a3b8; --accent:#38bdf8; --green:#34d399; --amber:#fbbf24; --red:#f87171; }
* { box-sizing:border-box; }
body { margin:0; font-family:Inter,system-ui,-apple-system,sans-serif; background:var(--bg); color:var(--text); line-height:1.5; }
nav { position:sticky; top:0; z-index:20; background:rgba(7,11,20,0.92); backdrop-filter:blur(10px); border-bottom:1px solid var(--border); }
.nav-in { max-width:1240px; margin:0 auto; padding:14px 20px; display:flex; align-items:center; justify-content:space-between; gap:16px; flex-wrap:wrap; }
.brand { display:flex; align-items:center; gap:10px; font-weight:800; font-size:1.15rem; color:#fff; text-decoration:none; letter-spacing:-0.02em; }
.brand span { color:var(--accent); }
.nav-links { display:flex; gap:8px; flex-wrap:wrap; }
.nav-links a { color:var(--muted); text-decoration:none; padding:7px 14px; border-radius:8px; font-size:0.9rem; font-weight:600; border:1px solid transparent; transition:all .15s; }
.nav-links a:hover { color:#fff; background:var(--card); border-color:var(--border); }
.nav-links a.active { color:#070b14; background:var(--accent); }
.wrap { max-width:1240px; margin:0 auto; padding:28px 20px 60px; }
.hero { background:linear-gradient(135deg,#0f172a 0%,#0b1f3a 100%); border:1px solid var(--border); border-radius:16px; padding:34px; margin-bottom:24px; }
.hero h1 { margin:0 0 10px; font-size:2rem; color:#fff; letter-spacing:-0.03em; }
.hero p { margin:0; color:var(--muted); max-width:780px; font-size:1.02rem; }
.cta-row { display:flex; gap:12px; margin-top:20px; flex-wrap:wrap; }
.btn { display:inline-block; padding:10px 18px; border-radius:10px; font-weight:700; text-decoration:none; font-size:0.92rem; border:1px solid var(--border); cursor:pointer; }
.btn-primary { background:var(--accent); color:#070b14; border-color:var(--accent); }
.btn-ghost { background:var(--card2); color:#fff; }
.grid4 { display:grid; grid-template-columns:repeat(auto-fit,minmax(220px,1fr)); gap:14px; margin-bottom:22px; }
.grid2 { display:grid; grid-template-columns:repeat(auto-fit,minmax(340px,1fr)); gap:18px; margin-bottom:22px; }
.stat { background:var(--card); border:1px solid var(--border); border-radius:12px; padding:18px; }
.stat .lbl { font-size:0.78rem; text-transform:uppercase; letter-spacing:0.06em; color:var(--muted); }
.stat .val { font-size:1.65rem; font-weight:800; color:#fff; margin-top:4px; }
.stat .sub { font-size:0.82rem; color:var(--green); margin-top:4px; }
.card { background:var(--card); border:1px solid var(--border); border-radius:14px; padding:20px; margin-bottom:20px; overflow-x:auto; }
.card h2 { margin:0 0 14px; font-size:1.12rem; color:#fff; display:flex; align-items:center; justify-content:space-between; gap:10px; flex-wrap:wrap; }
table { width:100%; border-collapse:collapse; font-size:0.88rem; }
th, td { text-align:left; padding:10px 12px; border-bottom:1px solid var(--border); }
th { color:var(--muted); font-weight:600; font-size:0.78rem; text-transform:uppercase; letter-spacing:0.04em; }
.mono { font-family:ui-monospace,SFMono-Regular,Menlo,monospace; font-size:0.83rem; }
.pill { display:inline-block; padding:3px 9px; border-radius:999px; font-size:0.75rem; font-weight:700; }
.pill-green { background:rgba(52,211,153,0.14); color:var(--green); }
.pill-blue { background:rgba(56,189,248,0.14); color:var(--accent); }
.pill-amber { background:rgba(251,191,36,0.14); color:var(--amber); }
pre { background:#060a12; border:1px solid var(--border); border-radius:10px; padding:14px; overflow-x:auto; font-size:0.84rem; color:#cbd5e1; margin:0; }
input[type=text] { background:#060a12; border:1px solid var(--border); color:#fff; padding:10px 14px; border-radius:10px; width:100%; max-width:460px; font-family:ui-monospace,monospace; font-size:0.86rem; }
.footer { text-align:center; color:var(--muted); font-size:0.82rem; margin-top:40px; }
</style></head><body>
<nav><div class="nav-in">
  <a class="brand" href="/">Cura<span>Hash</span> <small style="font-weight:500;color:var(--muted);font-size:0.8rem;">CURA · Testnet v0.4</small></a>
  <div class="nav-links">
    <a href="/" class="active">Projet</a>
    <a href="/pool">Pool Minage</a>
    <a href="/explorer">Explorer &amp; Molécules</a>
  </div>
</div></nav>
<div class="wrap">
  <div class="hero">
    <h1>Minage GPU utile pour la découverte d'antibiotiques</h1>
    <p>CuraHash (<strong>CURA</strong>) est une blockchain Layer-1 100 % open-source où chaque GPU crible de vraies molécules candidates (SMILES) dans de vraies poches protéiques cristallographiques RCSB PDB grâce à l'algorithme déterministe <strong>MolHash-V1</strong>.</p>
    <div class="cta-row">
      <a class="btn btn-primary" href="/pool">Ouvrir la Pool de Minage</a>
      <a class="btn btn-ghost" href="/explorer">Explorer Blocs &amp; Molécules</a>
      <a class="btn btn-ghost" href="/api/discoveries.csv">Télécharger CSV Découvertes</a>
    </div>
  </div>

  <div class="grid4">
    <div class="stat"><div class="lbl">Hauteur Réseau</div><div class="val" id="sHeight">...</div><div class="sub" id="sNet">Testnet privé</div></div>
    <div class="stat"><div class="lbl">Hashrate Pool</div><div class="val" id="sHr">...</div><div class="sub" id="sWorkers">0 worker</div></div>
    <div class="stat"><div class="lbl">Difficulté LWMA</div><div class="val" id="sDiff">...</div><div class="sub">Cible : 60 s / bloc</div></div>
    <div class="stat"><div class="lbl">Émission</div><div class="val" id="sSupply">...</div><div class="sub">21M phase 1 + 0,5 CURA tail</div></div>
  </div>

  <div class="grid2">
    <div class="card">
      <h2>Algorithme MolHash-V1 (100 % déterministe)</h2>
      <p style="color:var(--muted);margin-top:0;">Calcul 100 % entier (<code>i32/i64</code>, zéro flottant) garantissant une reproductibilité bit-à-bit entre <strong>NVIDIA, AMD, Intel et CPU</strong>.</p>
      <ul style="color:var(--muted);padding-left:18px;margin:0;">
        <li>Vraies structures X-ray RCSB PDB : <strong>1VQQ</strong> (MRSA PBP2a), <strong>4TZK</strong> (Tuberculose InhA), <strong>3QGT</strong> (Paludisme PfDHFR).</li>
        <li>32 scaffolds antibiotiques x 32^3 radicaux = <strong>1 048 576 molécules SMILES</strong> (validées RDKit) évaluées en pose 3D rigide.</li>
        <li>Vérification de chaque bloc sur CPU en <strong>&lt; 10 ms</strong>, <strong>&lt; 50 Mo VRAM</strong> par GPU.</li>
      </ul>
    </div>
    <div class="card">
      <h2>Tokenomics &amp; Utilité réelle de CURA</h2>
      <ul style="color:var(--muted);padding-left:18px;margin:0;">
        <li><strong>Fair Launch</strong> : 0 % pré-mine, 0 % ICO, 10 CURA / bloc (~21M phase 1), halving tous les 2 ans, tail emission 0,5 CURA.</li>
        <li><strong>Campagnes labos sur mesure</strong> : dépôt on-chain en <code>CURA</code> (<strong>50 % brûlés</strong> + <strong>50 % bonus mineurs</strong>).</li>
        <li><strong>Nœuds égalitaires = Pool intégrée</strong> : chaque <code>cura-node</code> fait nœud complet P2P + Pool Solo/PPLNS sans serveur central.</li>
        <li><strong>Sécurité &amp; Transparence</strong> : code MIT open-source, wallet chiffré local <code>Ed25519 + BIP39 + Argon2id + AES-256-GCM</code>.</li>
      </ul>
    </div>
  </div>
  <div class="footer">CuraHash Open-Source Project · MIT License · Les scores MolHash-V1 sont des prédictions computationnelles de recherche, non un avis médical.</div>
</div>
<script>
const fmtHr = v => v >= 1e6 ? (v/1e6).toFixed(2)+' M lig/s' : (v >= 1e3 ? (v/1e3).toFixed(1)+' k lig/s' : (v||0).toFixed(0)+' lig/s');
async function load(){
  const info = await fetch('/api/info').then(r=>r.json());
  document.getElementById('sHeight').textContent = '#' + info.height;
  document.getElementById('sNet').textContent = (info.testnet ? 'Testnet' : 'Mainnet') + ' · ' + info.peers + ' pairs P2P';
  document.getElementById('sHr').textContent = fmtHr(info.pool?.est_pool_hashrate_lps || 0);
  document.getElementById('sWorkers').textContent = (info.pool?.active_workers || 0) + ' worker(s) actif(s)';
  document.getElementById('sDiff').textContent = info.difficulty;
  document.getElementById('sSupply').textContent = (info.total_minted_mol / 1e8).toFixed(1) + ' CURA';
}
load(); setInterval(load, 5000);
</script></body></html>"#;

const POOL_HTML: &str = r#"<!doctype html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CuraHash Pool — Dashboard Minage Live</title>
<style>
:root { --bg:#070b14; --card:#0f172a; --card2:#131d33; --border:#1e293b; --text:#e2e8f0; --muted:#94a3b8; --accent:#38bdf8; --green:#34d399; --amber:#fbbf24; --red:#f87171; }
* { box-sizing:border-box; }
body { margin:0; font-family:Inter,system-ui,-apple-system,sans-serif; background:var(--bg); color:var(--text); line-height:1.5; }
nav { position:sticky; top:0; z-index:20; background:rgba(7,11,20,0.92); backdrop-filter:blur(10px); border-bottom:1px solid var(--border); }
.nav-in { max-width:1240px; margin:0 auto; padding:14px 20px; display:flex; align-items:center; justify-content:space-between; gap:16px; flex-wrap:wrap; }
.brand { display:flex; align-items:center; gap:10px; font-weight:800; font-size:1.15rem; color:#fff; text-decoration:none; letter-spacing:-0.02em; }
.brand span { color:var(--accent); }
.nav-links { display:flex; gap:8px; flex-wrap:wrap; }
.nav-links a { color:var(--muted); text-decoration:none; padding:7px 14px; border-radius:8px; font-size:0.9rem; font-weight:600; border:1px solid transparent; transition:all .15s; }
.nav-links a:hover { color:#fff; background:var(--card); border-color:var(--border); }
.nav-links a.active { color:#070b14; background:var(--accent); }
.wrap { max-width:1240px; margin:0 auto; padding:28px 20px 60px; }
.hero { background:linear-gradient(135deg,#0f172a 0%,#0b1f3a 100%); border:1px solid var(--border); border-radius:16px; padding:34px; margin-bottom:24px; }
.hero h1 { margin:0 0 10px; font-size:2rem; color:#fff; letter-spacing:-0.03em; }
.hero p { margin:0; color:var(--muted); max-width:780px; font-size:1.02rem; }
.cta-row { display:flex; gap:12px; margin-top:20px; flex-wrap:wrap; }
.btn { display:inline-block; padding:10px 18px; border-radius:10px; font-weight:700; text-decoration:none; font-size:0.92rem; border:1px solid var(--border); cursor:pointer; }
.btn-primary { background:var(--accent); color:#070b14; border-color:var(--accent); }
.btn-ghost { background:var(--card2); color:#fff; }
.grid4 { display:grid; grid-template-columns:repeat(auto-fit,minmax(220px,1fr)); gap:14px; margin-bottom:22px; }
.grid2 { display:grid; grid-template-columns:repeat(auto-fit,minmax(340px,1fr)); gap:18px; margin-bottom:22px; }
.stat { background:var(--card); border:1px solid var(--border); border-radius:12px; padding:18px; }
.stat .lbl { font-size:0.78rem; text-transform:uppercase; letter-spacing:0.06em; color:var(--muted); }
.stat .val { font-size:1.65rem; font-weight:800; color:#fff; margin-top:4px; }
.stat .sub { font-size:0.82rem; color:var(--green); margin-top:4px; }
.card { background:var(--card); border:1px solid var(--border); border-radius:14px; padding:20px; margin-bottom:20px; overflow-x:auto; }
.card h2 { margin:0 0 14px; font-size:1.12rem; color:#fff; display:flex; align-items:center; justify-content:space-between; gap:10px; flex-wrap:wrap; }
table { width:100%; border-collapse:collapse; font-size:0.88rem; }
th, td { text-align:left; padding:10px 12px; border-bottom:1px solid var(--border); }
th { color:var(--muted); font-weight:600; font-size:0.78rem; text-transform:uppercase; letter-spacing:0.04em; }
.mono { font-family:ui-monospace,SFMono-Regular,Menlo,monospace; font-size:0.83rem; }
.pill { display:inline-block; padding:3px 9px; border-radius:999px; font-size:0.75rem; font-weight:700; }
.pill-green { background:rgba(52,211,153,0.14); color:var(--green); }
.pill-blue { background:rgba(56,189,248,0.14); color:var(--accent); }
.pill-amber { background:rgba(251,191,36,0.14); color:var(--amber); }
pre { background:#060a12; border:1px solid var(--border); border-radius:10px; padding:14px; overflow-x:auto; font-size:0.84rem; color:#cbd5e1; margin:0; }
input[type=text] { background:#060a12; border:1px solid var(--border); color:#fff; padding:10px 14px; border-radius:10px; width:100%; max-width:460px; font-family:ui-monospace,monospace; font-size:0.86rem; }
.footer { text-align:center; color:var(--muted); font-size:0.82rem; margin-top:40px; }
</style></head><body>
<nav><div class="nav-in">
  <a class="brand" href="/">Cura<span>Hash</span> <small style="font-weight:500;color:var(--green);font-size:0.8rem;">POOL LIVE</small></a>
  <div class="nav-links">
    <a href="/">Projet</a>
    <a href="/pool" class="active">Pool Minage</a>
    <a href="/explorer">Explorer &amp; Molécules</a>
  </div>
</div></nav>
<div class="wrap">
  <div class="grid4">
    <div class="stat"><div class="lbl">Hashrate Pool Live</div><div class="val" style="color:var(--accent)" id="pHr">...</div><div class="sub" id="pMode">PPLNS</div></div>
    <div class="stat"><div class="lbl">Workers Actifs</div><div class="val" id="pWorkers">...</div><div class="sub" id="pShares">0 shares</div></div>
    <div class="stat"><div class="lbl">Blocs Pool / Hauteur</div><div class="val" id="pBlocks">...</div><div class="sub" id="pDiff">Diff: ...</div></div>
    <div class="stat"><div class="lbl">Frais Pool &amp; Diff Share</div><div class="val" id="pFee">...</div><div class="sub">Paiement direct coinbase</div></div>
  </div>

  <div class="card">
    <h2>Workers Connectés (Live) <span class="pill pill-green" id="pRefresh">Auto-refresh 4s</span></h2>
    <table>
      <thead><tr><th>Statut</th><th>Worker</th><th>Adresse</th><th>Hashrate Live</th><th>Shares (OK / Rej)</th><th>Meilleure Affinité</th><th>Dernier Share</th></tr></thead>
      <tbody id="tbWorkers"><tr><td colspan="7">Chargement...</td></tr></tbody>
    </table>
  </div>

  <div class="grid2">
    <div class="card">
      <h2>Statistiques Mineur par Adresse</h2>
      <div style="display:flex;gap:10px;flex-wrap:wrap;margin-bottom:14px;">
        <input type="text" id="addrInput" placeholder="cura1...">
        <button class="btn btn-primary" onclick="lookupMiner()">Consulter</button>
      </div>
      <div id="minerOut" style="color:var(--muted);font-size:0.9rem;">Entrez votre adresse <code>cura1...</code> pour voir vos shares, votre part PPLNS et vos workers.</div>
    </div>

    <div class="card">
      <h2>Connecter un Mineur (NVIDIA / AMD / Intel / CPU)</h2>
      <pre id="cmdBox">./cura-miner --node https://curahash.94.104.195.130.sslip.io \
  --address VOTRE_ADRESSE_CURA1 \
  --worker mon_rig --backend auto --devices all</pre>
      <p style="color:var(--muted);font-size:0.84rem;margin:10px 0 0;">API Opérateurs : <code>/api/pool/stats</code> · <code>/api/pool/workers</code> · <code>/api/pool/miner/:addr</code> · JSON-RPC <code>/rpc</code></p>
    </div>
  </div>

  <div class="card">
    <h2>Derniers Blocs Trouvés</h2>
    <table>
      <thead><tr><th>Hauteur</th><th>Hash Bloc</th><th>Difficulté</th><th>Récompense</th><th>Cible PDB</th><th>Affinité</th></tr></thead>
      <tbody id="tbBlocks"><tr><td colspan="6">Chargement...</td></tr></tbody>
    </table>
  </div>
</div>
<script>
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const fmtHr = v => v >= 1e6 ? (v/1e6).toFixed(2)+' M lig/s' : (v >= 1e3 ? (v/1e3).toFixed(1)+' k lig/s' : (v||0).toFixed(0)+' lig/s');
const ago = ts => { const d = Math.max(0, Math.floor(Date.now()/1000) - ts); return d < 60 ? d+'s' : Math.floor(d/60)+'m'; };

async function loadPool(){
  const [info, wk, bl] = await Promise.all([
    fetch('/api/info').then(r=>r.json()),
    fetch('/api/pool/workers').then(r=>r.json()),
    fetch('/api/blocks').then(r=>r.json()),
  ]);
  const pool = info.pool || {};
  document.getElementById('pHr').textContent = fmtHr(pool.est_pool_hashrate_lps || 0);
  document.getElementById('pMode').textContent = 'Mode ' + String(pool.mode || 'pplns').toUpperCase() + ' · Fenêtre ' + (pool.pplns_window || 500);
  document.getElementById('pWorkers').textContent = pool.active_workers ?? 0;
  document.getElementById('pShares').textContent = (pool.total_shares_accepted || 0) + ' shares acceptés';
  document.getElementById('pBlocks').textContent = (pool.blocks_found || 0) + ' / #' + info.height;
  document.getElementById('pDiff').textContent = 'Difficulté réseau : ' + info.difficulty;
  document.getElementById('pFee').textContent = ((pool.fee_bps || 0)/100).toFixed(2) + '% · diff ' + (pool.share_difficulty || 16);

  const now = Math.floor(Date.now()/1000);
  const ws = (wk.workers || []).sort((a,b) => b.last_seen - a.last_seen);
  document.getElementById('tbWorkers').innerHTML = ws.length ? ws.map(w => {
    const online = (now - w.last_seen) <= 120;
    return `<tr>
      <td><span class="pill ${online ? 'pill-green' : 'pill-amber'}">${online ? 'ACTIF' : 'INACTIF'}</span></td>
      <td><strong>${esc(w.worker)}</strong></td>
      <td class="mono">${esc(w.address.slice(0,22))}...</td>
      <td style="color:${online ? 'var(--accent)' : 'var(--muted)'};font-weight:700;">${online ? fmtHr(w.est_hashrate_lps) : '0 lig/s'}</td>
      <td>${w.shares_accepted} / ${w.shares_rejected}</td>
      <td style="color:var(--green);font-weight:700;">${(w.best_affinity_mkcal/1000).toFixed(3)} kcal/mol</td>
      <td style="color:var(--muted)">il y a ${ago(w.last_seen)}</td>
    </tr>`;
  }).join('') : '<tr><td colspan="7">Aucun worker connecté.</td></tr>';

  const blocks = (bl.blocks || []).slice(0, 15);
  document.getElementById('tbBlocks').innerHTML = blocks.map(b => `
    <tr>
      <td><strong>#${b.height}</strong></td>
      <td class="mono">${esc(b.hash.slice(0,20))}...</td>
      <td>${b.difficulty}</td>
      <td>${(b.reward_cura ?? 0).toFixed(2)} CURA</td>
      <td><span class="pill pill-blue">${esc(b.target_id)}</span></td>
      <td style="color:var(--green);font-weight:700;">${(b.affinity_kcal ?? 0).toFixed(3)} kcal/mol</td>
    </tr>`).join('');
}

async function lookupMiner(){
  const addr = document.getElementById('addrInput').value.trim();
  if(!addr) return;
  const r = await fetch('/api/pool/miner/' + encodeURIComponent(addr)).then(x=>x.json());
  document.getElementById('minerOut').innerHTML = `
    <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:10px;">
      <div class="stat"><div class="lbl">Shares Fenêtre PPLNS</div><div class="val" style="font-size:1.3rem">${r.shares_in_window ?? 0}</div></div>
      <div class="stat"><div class="lbl">Part PPLNS Estimée</div><div class="val" style="font-size:1.3rem;color:var(--green)">${(r.pplns_share_pct ?? 0).toFixed(2)}%</div></div>
      <div class="stat"><div class="lbl">Workers</div><div class="val" style="font-size:1.3rem">${(r.workers || []).length}</div></div>
    </div>`;
}
loadPool(); setInterval(loadPool, 4000);
</script></body></html>"#;

const EXPLORER_HTML: &str = r#"<!doctype html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CuraHash Explorer — Blocs, Campagnes PDB &amp; Molécules</title>
<style>
:root { --bg:#070b14; --card:#0f172a; --card2:#131d33; --border:#1e293b; --text:#e2e8f0; --muted:#94a3b8; --accent:#38bdf8; --green:#34d399; --amber:#fbbf24; --red:#f87171; }
* { box-sizing:border-box; }
body { margin:0; font-family:Inter,system-ui,-apple-system,sans-serif; background:var(--bg); color:var(--text); line-height:1.5; }
nav { position:sticky; top:0; z-index:20; background:rgba(7,11,20,0.92); backdrop-filter:blur(10px); border-bottom:1px solid var(--border); }
.nav-in { max-width:1240px; margin:0 auto; padding:14px 20px; display:flex; align-items:center; justify-content:space-between; gap:16px; flex-wrap:wrap; }
.brand { display:flex; align-items:center; gap:10px; font-weight:800; font-size:1.15rem; color:#fff; text-decoration:none; letter-spacing:-0.02em; }
.brand span { color:var(--accent); }
.nav-links { display:flex; gap:8px; flex-wrap:wrap; }
.nav-links a { color:var(--muted); text-decoration:none; padding:7px 14px; border-radius:8px; font-size:0.9rem; font-weight:600; border:1px solid transparent; transition:all .15s; }
.nav-links a:hover { color:#fff; background:var(--card); border-color:var(--border); }
.nav-links a.active { color:#070b14; background:var(--accent); }
.wrap { max-width:1240px; margin:0 auto; padding:28px 20px 60px; }
.hero { background:linear-gradient(135deg,#0f172a 0%,#0b1f3a 100%); border:1px solid var(--border); border-radius:16px; padding:34px; margin-bottom:24px; }
.hero h1 { margin:0 0 10px; font-size:2rem; color:#fff; letter-spacing:-0.03em; }
.hero p { margin:0; color:var(--muted); max-width:780px; font-size:1.02rem; }
.cta-row { display:flex; gap:12px; margin-top:20px; flex-wrap:wrap; }
.btn { display:inline-block; padding:10px 18px; border-radius:10px; font-weight:700; text-decoration:none; font-size:0.92rem; border:1px solid var(--border); cursor:pointer; }
.btn-primary { background:var(--accent); color:#070b14; border-color:var(--accent); }
.btn-ghost { background:var(--card2); color:#fff; }
.grid4 { display:grid; grid-template-columns:repeat(auto-fit,minmax(220px,1fr)); gap:14px; margin-bottom:22px; }
.grid2 { display:grid; grid-template-columns:repeat(auto-fit,minmax(340px,1fr)); gap:18px; margin-bottom:22px; }
.stat { background:var(--card); border:1px solid var(--border); border-radius:12px; padding:18px; }
.stat .lbl { font-size:0.78rem; text-transform:uppercase; letter-spacing:0.06em; color:var(--muted); }
.stat .val { font-size:1.65rem; font-weight:800; color:#fff; margin-top:4px; }
.stat .sub { font-size:0.82rem; color:var(--green); margin-top:4px; }
.card { background:var(--card); border:1px solid var(--border); border-radius:14px; padding:20px; margin-bottom:20px; overflow-x:auto; }
.card h2 { margin:0 0 14px; font-size:1.12rem; color:#fff; display:flex; align-items:center; justify-content:space-between; gap:10px; flex-wrap:wrap; }
table { width:100%; border-collapse:collapse; font-size:0.88rem; }
th, td { text-align:left; padding:10px 12px; border-bottom:1px solid var(--border); }
th { color:var(--muted); font-weight:600; font-size:0.78rem; text-transform:uppercase; letter-spacing:0.04em; }
.mono { font-family:ui-monospace,SFMono-Regular,Menlo,monospace; font-size:0.83rem; }
.pill { display:inline-block; padding:3px 9px; border-radius:999px; font-size:0.75rem; font-weight:700; }
.pill-green { background:rgba(52,211,153,0.14); color:var(--green); }
.pill-blue { background:rgba(56,189,248,0.14); color:var(--accent); }
.pill-amber { background:rgba(251,191,36,0.14); color:var(--amber); }
pre { background:#060a12; border:1px solid var(--border); border-radius:10px; padding:14px; overflow-x:auto; font-size:0.84rem; color:#cbd5e1; margin:0; }
input[type=text] { background:#060a12; border:1px solid var(--border); color:#fff; padding:10px 14px; border-radius:10px; width:100%; max-width:460px; font-family:ui-monospace,monospace; font-size:0.86rem; }
.footer { text-align:center; color:var(--muted); font-size:0.82rem; margin-top:40px; }
</style></head><body>
<nav><div class="nav-in">
  <a class="brand" href="/">Cura<span>Hash</span> <small style="font-weight:500;color:var(--accent);font-size:0.8rem;">EXPLORER</small></a>
  <div class="nav-links">
    <a href="/">Projet</a>
    <a href="/pool">Pool Minage</a>
    <a href="/explorer" class="active">Explorer &amp; Molécules</a>
  </div>
</div></nav>
<div class="wrap">
  <div class="card">
    <h2>Campagnes Protéiques Actives (Structures RCSB PDB Réelles)</h2>
    <table>
      <thead><tr><th>ID</th><th>Cible Protéique</th><th>Maladie</th><th>Référence PDB</th><th>Affinité Seuil</th><th>Meilleur Score</th><th>Candidats</th></tr></thead>
      <tbody id="tbCamps"><tr><td colspan="7">Chargement...</td></tr></tbody>
    </table>
  </div>

  <div class="card">
    <h2>Dernières Molécules SMILES Découvertes <a class="btn btn-ghost" style="padding:6px 12px;font-size:0.8rem;" href="/api/discoveries.csv">Export CSV</a></h2>
    <table>
      <thead><tr><th>Cible</th><th>Affinité</th><th>Scaffold | SMILES</th><th>Poids Mol.</th><th>Lipinski</th><th>Hash Preuve</th></tr></thead>
      <tbody id="tbDisc"><tr><td colspan="6">Chargement...</td></tr></tbody>
    </table>
  </div>

  <div class="card">
    <h2>Blocs Récents</h2>
    <table>
      <thead><tr><th>Hauteur</th><th>Hash</th><th>Difficulté</th><th>Tx</th><th>Récompense</th><th>Cible</th></tr></thead>
      <tbody id="tbBlocks"><tr><td colspan="6">Chargement...</td></tr></tbody>
    </table>
  </div>
</div>
<script>
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
async function loadExp(){
  const [camps, disc, bl] = await Promise.all([
    fetch('/api/campaigns').then(r=>r.json()),
    fetch('/api/discoveries').then(r=>r.json()),
    fetch('/api/blocks').then(r=>r.json()),
  ]);
  document.getElementById('tbCamps').innerHTML = (camps.campaigns || []).map(c => `
    <tr>
      <td><span class="pill pill-blue">${esc(c.target_id)}</span></td>
      <td><strong>${esc(c.name)}</strong></td>
      <td style="color:var(--muted)">${esc(c.disease)}</td>
      <td class="mono">${esc(c.pdb)}</td>
      <td>${(c.min_affinity_kcal ?? -4.5).toFixed(2)} kcal/mol</td>
      <td style="color:var(--green);font-weight:700;">${c.best_affinity_kcal < 0 ? Number(c.best_affinity_kcal).toFixed(3)+' kcal/mol' : '—'}</td>
      <td>${c.candidates_found ?? 0}</td>
    </tr>`).join('');

  document.getElementById('tbDisc').innerHTML = (disc.discoveries || []).slice(0, 30).map(d => `
    <tr>
      <td><span class="pill pill-blue">${esc(d.target_id)}</span></td>
      <td style="color:var(--green);font-weight:700;">${(d.affinity_mkcal/1000).toFixed(3)} kcal/mol</td>
      <td class="mono">${esc(d.formula)}</td>
      <td>${d.molecular_weight_da} Da</td>
      <td><span class="pill ${d.lipinski_pass ? 'pill-green' : 'pill-amber'}">${d.lipinski_pass ? 'PASS' : 'WARN'}</span></td>
      <td class="mono">${esc(Array.isArray(d.proof_hash) ? d.proof_hash.slice(0,8).map(x=>x.toString(16).padStart(2,'0')).join('') : String(d.proof_hash||'').slice(0,16))}...</td>
    </tr>`).join('');

  document.getElementById('tbBlocks').innerHTML = (bl.blocks || []).slice(0, 25).map(b => `
    <tr>
      <td><strong>#${b.height}</strong></td>
      <td class="mono">${esc(b.hash.slice(0,22))}...</td>
      <td>${b.difficulty}</td>
      <td>${b.tx_count}</td>
      <td>${(b.reward_cura ?? 0).toFixed(2)} CURA</td>
      <td><span class="pill pill-blue">${esc(b.target_id)}</span></td>
    </tr>`).join('');
}
loadExp(); setInterval(loadExp, 6000);
</script></body></html>"#;
