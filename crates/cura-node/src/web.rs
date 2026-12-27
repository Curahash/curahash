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
            let txid = {
                let mut c = st.chain.write().await;
                c.add_tx(tx.clone())?
            };
            st.p2p.broadcast(P2pMsg::NewTx { tx });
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
            validate_address(miner_address)?;
            let payouts = st.pool.read().await.pplns_weights();
            let share_diff = st.pool.read().await.share_difficulty;
            let pool_mode = st.pool.read().await.mode;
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
            let worker = params["worker"].as_str().unwrap_or("default");
            let reported_lps = params["hashrate_lps"].as_f64().unwrap_or(0.0);
            let mut block: Block = serde_json::from_value(params["block"].clone())?;

            let share_diff = st.pool.read().await.share_difficulty;
            let (is_valid_share, is_valid_block, cand) = {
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
                (ok_share, ok_block, cand)
            };

            if !is_valid_share {
                st.pool.write().await.record_reject(address, worker);
                return Err(anyhow::anyhow!("share below difficulty or affinity threshold"));
            }

            st.pool
                .write()
                .await
                .record_share(address, worker, share_diff, cand.affinity_mkcal, reported_lps);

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
                pool.record_share(
                    &block.header.miner_address,
                    worker,
                    block.header.difficulty,
                    cand.affinity_mkcal,
                    reported_lps,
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

async fn index_html() -> Html<&'static str> {
    Html(SITE_HTML)
}

const SITE_HTML: &str = r#"<!DOCTYPE html>
<html lang="fr">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>CuraHash (CURA) — Open-Source Proof-of-Useful-Work for Antibiotic Discovery</title>
<style>
  :root { --bg:#070b14; --card:#0f172a; --border:#1e293b; --text:#e2e8f0; --muted:#94a3b8; --accent:#22d3ee; --green:#34d399; --purple:#a78bfa; }
  * { box-sizing:border-box; margin:0; padding:0; }
  body { font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif; background:var(--bg); color:var(--text); line-height:1.5; }
  .wrap { max-width:1180px; margin:0 auto; padding:24px 18px 60px; }
  header { display:flex; flex-wrap:wrap; justify-content:space-between; align-items:center; gap:12px; padding-bottom:20px; border-bottom:1px solid var(--border); margin-bottom:24px; }
  .brand { font-size:1.55rem; font-weight:800; letter-spacing:-.02em; color:#fff; }
  .brand span { color:var(--accent); }
  .badge { display:inline-block; padding:4px 10px; border-radius:999px; font-size:.78rem; font-weight:600; background:rgba(34,211,238,.12); color:var(--accent); border:1px solid rgba(34,211,238,.3); }
  .hero { background:linear-gradient(135deg,#0f172a,#111827 60%,#0c2a3a); border:1px solid var(--border); border-radius:16px; padding:28px; margin-bottom:22px; }
  .hero h1 { font-size:1.8rem; margin-bottom:10px; color:#fff; }
  .hero p { color:var(--muted); max-width:860px; font-size:.98rem; }
  .grid4 { display:grid; grid-template-columns:repeat(auto-fit,minmax(210px,1fr)); gap:14px; margin-bottom:22px; }
  .stat { background:var(--card); border:1px solid var(--border); border-radius:12px; padding:16px; }
  .stat .k { font-size:.78rem; color:var(--muted); text-transform:uppercase; letter-spacing:.05em; }
  .stat .v { font-size:1.45rem; font-weight:700; color:#fff; margin-top:4px; }
  .stat .s { font-size:.8rem; color:var(--green); margin-top:2px; }
  .grid2 { display:grid; grid-template-columns:repeat(auto-fit,minmax(320px,1fr)); gap:16px; margin-bottom:22px; }
  .card { background:var(--card); border:1px solid var(--border); border-radius:14px; padding:20px; margin-bottom:20px; }
  .card h2 { font-size:1.1rem; color:#fff; margin-bottom:12px; display:flex; justify-content:space-between; align-items:center; }
  .card ul { padding-left:18px; color:var(--muted); font-size:.92rem; }
  .card li { margin-bottom:6px; }
  .card li strong { color:var(--text); }
  table { width:100%; border-collapse:collapse; font-size:.86rem; }
  th, td { text-align:left; padding:9px 8px; border-bottom:1px solid var(--border); }
  th { color:var(--muted); font-weight:600; font-size:.76rem; text-transform:uppercase; }
  code { font-family:ui-monospace,SFMono-Regular,Menlo,monospace; background:#020617; padding:2px 6px; border-radius:5px; color:var(--accent); font-size:.82rem; }
  pre { background:#020617; border:1px solid var(--border); border-radius:10px; padding:12px; overflow-x:auto; font-size:.8rem; color:#cbd5e1; margin-top:8px; }
  a.btn { display:inline-block; padding:6px 12px; border-radius:8px; background:var(--accent); color:#04131b; font-weight:700; text-decoration:none; font-size:.8rem; }
  .mono { font-family:ui-monospace,SFMono-Regular,Menlo,monospace; font-size:.8rem; }
</style>
</head>
<body>
<div class="wrap">
  <header>
    <div class="brand">Cura<span>Hash</span> (CURA)</div>
    <div>
      <span class="badge" id="netBadge">MolHash-V1 · PoUW</span>
      <span class="badge" id="poolBadge" style="margin-left:6px;">Pool: Solo/PPLNS</span>
    </div>
  </header>

  <section class="hero">
    <h1>Blockchain PoUW Open-Source pour la Découverte d'Antibiotiques &amp; Molécules</h1>
    <p>Chaque bloc miné sur <strong>CuraHash (CURA)</strong> exécute un criblage déterministe <strong>MolHash-V1</strong> (affinité ligand-récepteur en arithmétique entière <code>i32/i64</code>) sur des cibles protéiques open-source (MRSA, tuberculose MDR-TB, paludisme…). Tous les nœuds sont égaux (zéro serveur maître), intègrent nativement une <strong>pool Solo + PPLNS</strong> et vérifient chaque bloc en <code>&lt; 1 ms</code> sur CPU.</p>
  </section>

  <div class="grid4">
    <div class="stat"><div class="k">Hauteur de Bloc</div><div class="v" id="stHeight">—</div><div class="s" id="stPeers">Pairs P2P : —</div></div>
    <div class="stat"><div class="k">Difficulté (LWMA)</div><div class="v" id="stDiff">—</div><div class="s" id="stReward">Récompense : —</div></div>
    <div class="stat"><div class="k">Pool Intégrée</div><div class="v" id="stPoolMode">—</div><div class="s" id="stWorkers">Workers actifs : —</div></div>
    <div class="stat"><div class="k">CURA Émis / Brûlés</div><div class="v" id="stSupply">—</div><div class="s" id="stDisc">Molécules publiées : —</div></div>
  </div>

  <div class="grid2">
    <div class="card">
      <h2>Tokenomics &amp; Utilité On-Chain</h2>
      <ul>
        <li><strong>Fair Launch :</strong> 0 % pré-mine, 0 % ICO — 100 % miné publiquement.</li>
        <li><strong>Émission :</strong> 21 000 000 CURA (phase initiale), 20 CURA/bloc (60 s), halving tous les 2 ans + émission perpétuelle 0,5 CURA/bloc.</li>
        <li><strong>Campagnes Scientifiques (<code>SubmitCampaign</code>) :</strong> dépôt en CURA pour ajouter une cible protéique — <strong>50 % brûlés</strong> (déflation) + <strong>50 % bonus mineurs</strong>.</li>
        <li><strong>Gouvernance (<code>VoteCampaign</code>) :</strong> les détenteurs votent les maladies prioritaires.</li>
      </ul>
    </div>
    <div class="card">
      <h2>API Opérateurs de Pool (Node = Pool)</h2>
      <ul>
        <li>Lancer un nœud égal en mode <strong>Solo</strong> ou <strong>PPLNS</strong> :</li>
      </ul>
      <pre>cura-node --datadir ./data --port 8350 --rpc-port 8352 \
  --pool-mode pplns --pool-fee-bps 100 --pool-fee-address cura1...</pre>
      <ul style="margin-top:10px;">
        <li><strong>REST Pool API :</strong> <code>GET /api/pool/stats</code> · <code>/api/pool/workers</code> · <code>/api/pool/miner/:addr</code></li>
        <li><strong>JSON-RPC Mineurs :</strong> <code>POST /rpc</code> → <code>getwork</code>, <code>submitshare</code>, <code>submitblock</code></li>
      </ul>
    </div>
  </div>

  <div class="card">
    <h2>Mineurs &amp; Hashrate Live (Pool Intégrée)</h2>
    <table>
      <thead><tr><th>Worker</th><th>Adresse</th><th>Hashrate Live</th><th>Shares (OK / Rej)</th><th>Meilleure Affinité</th></tr></thead>
      <tbody id="tbWorkers"><tr><td colspan="5">Aucun worker actif...</td></tr></tbody>
    </table>
  </div>

  <div class="card">
    <h2>Campagnes Scientifiques Actives (Vraies Poches RCSB PDB)</h2>
    <table>
      <thead><tr><th>ID</th><th>Protéine Cible</th><th>Maladie</th><th>PDB</th><th>Bonus Pool</th><th>Meilleure Affinité</th><th>Candidats</th></tr></thead>
      <tbody id="tbCampaigns"><tr><td colspan="7">Chargement…</td></tr></tbody>
    </table>
  </div>

  <div class="card">
    <h2>Meilleures Molécules Découvertes (Open-Source) <a class="btn" href="/api/discoveries.csv">Télécharger CSV</a></h2>
    <table>
      <thead><tr><th>Cible</th><th>Scaffold | SMILES Valide</th><th>Affinité (kcal/mol)</th><th>Masse (Da)</th><th>Atomes</th><th>Lipinski</th><th>Nonce</th></tr></thead>
      <tbody id="tbDisc"><tr><td colspan="7">En attente des premiers blocs…</td></tr></tbody>
    </table>
  </div>

  <div class="card">
    <h2>Derniers Blocs &amp; Mineurs</h2>
    <table>
      <thead><tr><th>Hauteur</th><th>Hash</th><th>Cible</th><th>Affinité</th><th>Mineur</th><th>Tx / Payouts</th></tr></thead>
      <tbody id="tbBlocks"><tr><td colspan="6">Chargement…</td></tr></tbody>
    </table>
  </div>
</div>
<script>
async function refresh() {
  try {
    const [info, blocks, camps, disc, wk] = await Promise.all([
      fetch('/api/info').then(r=>r.json()),
      fetch('/api/blocks').then(r=>r.json()),
      fetch('/api/campaigns').then(r=>r.json()),
      fetch('/api/discoveries').then(r=>r.json()),
      fetch('/api/pool/workers').then(r=>r.json()),
    ]);
    const fmtHr = (v) => v >= 1e6 ? (v/1e6).toFixed(2)+' M lig/s' : (v >= 1e3 ? (v/1e3).toFixed(1)+' k lig/s' : v.toFixed(0)+' lig/s');
    document.getElementById('netBadge').textContent = (info.testnet ? 'TESTNET' : 'MAINNET') + ' · MolHash-V1';
    document.getElementById('poolBadge').textContent = 'Pool: ' + (info.pool?.mode || 'solo').toUpperCase();
    document.getElementById('stHeight').textContent = '#' + info.height;
    document.getElementById('stPeers').textContent = 'Pairs P2P : ' + info.peers;
    document.getElementById('stDiff').textContent = info.difficulty;
    document.getElementById('stReward').textContent = 'Récompense : ' + info.block_reward;
    document.getElementById('stPoolMode').textContent = (info.pool?.mode || 'solo').toUpperCase() + ' (' + ((info.pool?.fee_bps||0)/100).toFixed(1) + '%)';
    document.getElementById('stWorkers').textContent = 'Hashrate: ' + fmtHr(info.pool?.est_pool_hashrate_lps || 0) + ' · Workers: ' + (info.pool?.active_workers ?? 0);
    const minted = (info.total_minted_mol / 1e8).toFixed(2);
    const burned = (info.total_burned_mol / 1e8).toFixed(2);
    document.getElementById('stSupply').textContent = minted + ' / ' + burned;
    document.getElementById('stDisc').textContent = 'Molécules publiées : ' + info.discoveries_count;

    const ws = wk.workers || [];
    document.getElementById('tbWorkers').innerHTML = ws.length ? ws.map(w => `<tr><td><strong>${w.worker}</strong></td><td class="mono">${w.address.slice(0,24)}...</td><td style="color:var(--accent);font-weight:700;">${fmtHr(w.est_hashrate_lps || 0)}</td><td>${w.shares_accepted} / ${w.shares_rejected}</td><td style="color:var(--green);font-weight:700;">${(w.best_affinity_mkcal/1000).toFixed(3)} kcal/mol</td></tr>`).join('') : '<tr><td colspan="5">Aucun worker actif...</td></tr>';

    document.getElementById('tbCampaigns').innerHTML = (camps.campaigns || []).map(c => `
      <tr>
        <td class="mono">${c.target_id}</td>
        <td><strong>${c.name}</strong></td>
        <td>${c.disease}</td>
        <td class="mono">${c.pdb}</td>
        <td>${c.bonus_pool_cura.toFixed(2)} CURA</td>
        <td style="color:var(--green);font-weight:700;">${c.candidates_found ? c.best_affinity_kcal.toFixed(3)+' kcal/mol' : '—'}</td>
        <td>${c.candidates_found}</td>
      </tr>`).join('');

    const ds = disc.discoveries || [];
    document.getElementById('tbDisc').innerHTML = ds.length ? ds.slice(0,15).map(d => `
      <tr>
        <td class="mono">${d.target_id}</td>
        <td class="mono">${d.formula}</td>
        <td style="color:var(--green);font-weight:700;">${(d.affinity_mkcal/1000).toFixed(3)}</td>
        <td>${d.molecular_weight_da} Da</td>
        <td>${d.heavy_atoms}</td>
        <td>${d.lipinski_pass ? 'PASS' : 'WARN'}</td>
        <td class="mono">${d.nonce}</td>
      </tr>`).join('') : '<tr><td colspan="7">En attente des premiers blocs minés…</td></tr>';

    document.getElementById('tbBlocks').innerHTML = (blocks.blocks || []).slice(0,15).map(b => `
      <tr>
        <td><strong>#${b.height}</strong></td>
        <td class="mono">${b.hash.slice(0,16)}…</td>
        <td class="mono">${b.target_id}</td>
        <td style="color:var(--green);">${b.height ? b.affinity_kcal.toFixed(3)+' kcal/mol' : 'Genesis'}</td>
        <td class="mono">${b.miner ? b.miner.slice(0,22)+'…' : 'Genesis (0 pre-mine)'}</td>
        <td>${b.tx_count} tx · ${b.payouts} out</td>
      </tr>`).join('');
  } catch (e) { console.error(e); }
}
refresh();
setInterval(refresh, 4000);
</script>
</body>
</html>
"#;
