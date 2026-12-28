mod chain;
mod p2p;
mod pool;
mod storage;
mod web;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, ValueEnum};
use tokio::sync::RwLock;

use crate::chain::Chain;
use crate::p2p::{start_p2p, P2pHub};
use crate::pool::{BuiltinPool, PoolMode};
use crate::web::{build_router, AppState};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PoolModeArg {
    Solo,
    Pplns,
}

#[derive(Parser)]
#[command(name = "cura-node", about = "CuraHash (CURA) Full Equal-Peer Node + Built-in Solo/PPLNS Pool + Explorer")]
struct Cli {
    #[arg(long, default_value = "./data")]
    datadir: PathBuf,
    #[arg(long, default_value = "0.0.0.0")]
    listen: String,
    #[arg(long, default_value_t = 8350)]
    port: u16,
    /// Publicly advertised P2P address (e.g. 94.104.195.130:8350)
    #[arg(long)]
    advertise: Option<String>,
    /// Peer addresses to connect to (can be specified multiple times)
    #[arg(long)]
    connect: Vec<String>,
    /// Disable built-in default seed peers (for isolated local networks)
    #[arg(long, default_value_t = false)]
    no_seeds: bool,
    #[arg(long, default_value = "0.0.0.0")]
    rpc_listen: String,
    #[arg(long, default_value_t = 8352)]
    rpc_port: u16,
    /// Built-in pool mode: solo or pplns
    #[arg(long, value_enum, default_value_t = PoolModeArg::Solo)]
    pool_mode: PoolModeArg,
    /// Pool operator fee in basis points (100 = 1.0%)
    #[arg(long, default_value_t = 200)]
    pool_fee_bps: u16,
    /// Pool operator fee recipient address (cura1...)
    #[arg(long, default_value = "")]
    pool_fee_address: String,
    /// PPLNS share window size
    #[arg(long, default_value_t = 500)]
    pool_window: usize,
    /// Share difficulty for built-in pool
    #[arg(long, default_value_t = 16)]
    share_difficulty: u64,
    /// Run on Testnet (lower starting difficulty for fast local testing)
    #[arg(long, default_value_t = false)]
    testnet: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cura_node=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let chain_obj = Chain::open(&cli.datadir, cli.testnet)?;
    let mut initial_peers = chain_obj.storage.load_peers();
    for p in &cli.connect {
        if !initial_peers.contains(p) {
            initial_peers.push(p.clone());
        }
    }
    if cli.testnet && !cli.no_seeds && cli.connect.is_empty() {
        for seed in ["curahash.be:8350", "94.104.195.130:8350", "135.126.221.201:8350"] {
            let s = seed.to_string();
            if !initial_peers.contains(&s) && cli.advertise.as_deref() != Some(seed) {
                initial_peers.push(s);
            }
        }
    }

    let p2p_bind = format!("{}:{}", cli.listen, cli.port);
    let advertise = cli.advertise.unwrap_or_else(|| format!("127.0.0.1:{}", cli.port));
    let chain = Arc::new(RwLock::new(chain_obj));
    let hub = P2pHub::new(advertise, initial_peers);

    let mode = match cli.pool_mode {
        PoolModeArg::Solo => PoolMode::Solo,
        PoolModeArg::Pplns => PoolMode::Pplns,
    };
    let mut pool_inner = BuiltinPool::new(
        mode,
        cli.pool_fee_bps,
        cli.pool_fee_address,
        cli.pool_window,
        cli.share_difficulty,
    );
    pool_inner.load_from_disk(&cli.datadir);
    let pool = Arc::new(RwLock::new(pool_inner));

    start_p2p(p2p_bind, hub.clone(), chain.clone()).await?;

    // Decentralized P2P network telemetry gossip (nodes, miners & hashrate across the whole blockchain)
    {
        let hb_hub = hub.clone();
        let hb_chain = chain.clone();
        let hb_pool = pool.clone();
    let hb_datadir = cli.datadir.clone();
        let node_id = blake3::hash(format!("{}-{}", hb_hub.listen_addr, std::process::id()).as_bytes())
            .to_hex()[..16]
            .to_string();
        tokio::spawn(async move {
            loop {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let height = hb_chain.read().await.height();
                let (active_workers, active_miners, pool_hashrate_lps) = {
                    let p = hb_pool.read().await;
                    let mut uniq = std::collections::BTreeSet::new();
                    let mut wcnt = 0usize;
                    let mut hr = 0.0f64;
                    for w in p.workers.values() {
                        if now.saturating_sub(w.last_seen) <= 180 {
                            wcnt += 1;
                            uniq.insert(w.address.clone());
                            hr += w.reported_hashrate_lps;
                        }
                    }
                    (wcnt, uniq.len(), hr)
                };
                let entry = crate::p2p::NodeStatEntry {
                    node_id: node_id.clone(),
                    listen_addr: hb_hub.listen_addr.clone(),
                    active_workers,
                    active_miners,
                    pool_hashrate_lps,
                    height,
                    ts: now,
                };
                hb_hub.record_node_stats(entry).await;
                hb_hub.broadcast(crate::p2p::P2pMsg::NodeStats {
                    node_id: node_id.clone(),
                    listen_addr: hb_hub.listen_addr.clone(),
                    active_workers,
                    active_miners,
                    pool_hashrate_lps,
                    height,
                    ts: now,
                });
                hb_pool.read().await.save_to_disk(&hb_datadir);
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            }
        });
    }

    // Optional built-in background AutoDock Vina certifier for every equal full node:
    // if scripts/vina_certifier.py and a Python env with vina+rdkit exist locally,
    // certify new P2P/local discoveries every 5 minutes automatically.
    if std::env::var("CURA_AUTO_VINA").ok().as_deref() == Some("1") {
        let vina_port = cli.rpc_port;
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(45)).await;
            let script = std::path::Path::new("scripts/vina_certifier.py");
            if !script.exists() {
                return;
            }
            let py = if std::path::Path::new(".venv_vina/bin/python").exists() {
                ".venv_vina/bin/python"
            } else {
                "python3"
            };
            let check = tokio::process::Command::new(py)
                .args(["-c", "import rdkit, vina, meeko"])
                .output()
                .await;
            if !matches!(check, Ok(o) if o.status.success()) {
                return;
            }
            tracing::info!("AutoDock Vina local certifier detected ({py}); certifying discoveries every 5 min");
            let node_url = format!("http://127.0.0.1:{vina_port}");
            loop {
                let _ = tokio::process::Command::new(py)
                    .arg("scripts/vina_certifier.py")
                    .env("CURA_NODE_URL", &node_url)
                    .env("CURA_PDB_DIR", "data_pdb")
                    .env("CURA_CERT_MAX", "50")
                    .output()
                    .await;
                if std::path::Path::new("scripts/enrich_pubchem_zinc.py").exists() {
                    let _ = tokio::process::Command::new(py)
                        .arg("scripts/enrich_pubchem_zinc.py")
                        .output()
                        .await;
                }
                tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            }
        });
    }

    let app_state = Arc::new(AppState {
        chain: chain.clone(),
        p2p: hub.clone(),
        pool: pool.clone(),
    });
    let router = build_router(app_state);
    let rpc_bind = format!("{}:{}", cli.rpc_listen, cli.rpc_port);
    let listener = tokio::net::TcpListener::bind(&rpc_bind).await?;
    tracing::info!("CuraHash RPC + Pool API + Web Explorer listening on http://{rpc_bind}");
    axum::serve(listener, router).await?;
    Ok(())
}
