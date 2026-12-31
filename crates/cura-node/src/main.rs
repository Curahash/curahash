mod certified;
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
    Disabled,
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
    /// Built-in pool mode: solo, pplns, or disabled
    #[arg(long, value_enum, default_value_t = PoolModeArg::Solo)]
    pool_mode: PoolModeArg,
    /// Disable built-in pool (pure daemon / external-pool mode for 2Miners, MiningCore, exchanges)
    #[arg(long, default_value_t = false)]
    no_pool: bool,
    /// Opt-in: run local plain-text scripts/vina_certifier.py using an already-installed Python/Vina/RDKit venv (never downloads or installs packages)
    #[arg(long, default_value_t = false)]
    enable_local_vina: bool,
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

    let mode = if cli.no_pool {
        PoolMode::Disabled
    } else {
        match cli.pool_mode {
            PoolModeArg::Solo => PoolMode::Solo,
            PoolModeArg::Pplns => PoolMode::Pplns,
            PoolModeArg::Disabled => PoolMode::Disabled,
        }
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

    // Initialize local certified discovery directory (<datadir>/certified or /var/lib/curahash/certified).
    let cert_dir = certified::init_certified_dir(&cli.datadir);

    // Optional local AutoDock Vina + RDKit certifier (STRICTLY OPT-IN via --enable-local-vina).
    // Security guarantee: cura-node NEVER embeds/extracts hidden scripts and NEVER runs pip/curl
    // or downloads external packages at runtime. Operators who want local scientific certification
    // inspect scripts/vina_certifier.py directly, install rdkit/vina/meeko themselves (see
    // scripts/install_vina_rdkit.sh), and pass --enable-local-vina.
    if cli.enable_local_vina {
        let vina_port = cli.rpc_port;
        let data_dir_vina = cli.datadir.clone();
        let cert_dir_vina = cert_dir.clone();
        let hub_vina = hub.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(25)).await;

            let script_path = std::path::PathBuf::from("scripts/vina_certifier.py");
            if !script_path.exists() {
                tracing::warn!(
                    "--enable-local-vina requested, but plain-text scripts/vina_certifier.py not found in working directory; skipping local Vina (P2P certified sync remains active)"
                );
                return;
            }

            let pdb_dir = if std::path::Path::new("data_pdb").exists() {
                std::path::PathBuf::from("data_pdb")
            } else {
                let d = data_dir_vina.join("pdb");
                let _ = std::fs::create_dir_all(&d);
                d
            };

            let local_venv_py = data_dir_vina.join("venv_vina/bin/python");
            let candidates: Vec<String> = vec![
                ".venv_vina/bin/python".to_string(),
                local_venv_py.to_string_lossy().to_string(),
                "python3".to_string(),
            ];
            let mut chosen_py: Option<String> = None;
            for cand in &candidates {
                if cand != "python3" && !std::path::Path::new(cand).exists() {
                    continue;
                }
                let ok = tokio::process::Command::new(cand)
                    .args(["-c", "import rdkit, vina, meeko"])
                    .output()
                    .await
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if ok {
                    chosen_py = Some(cand.clone());
                    break;
                }
            }

            let Some(py) = chosen_py else {
                tracing::warn!(
                    "--enable-local-vina requested, but Python rdkit/vina/meeko is not installed. Run scripts/install_vina_rdkit.sh manually if you wish to certify locally (P2P sync remains active)."
                );
                return;
            };

            tracing::info!(
                "Opt-in local AutoDock Vina certifier active ({py}, script={}, cert_dir={cert_dir_vina})",
                script_path.display()
            );
            let node_url = format!("http://127.0.0.1:{vina_port}");
            loop {
                let before: std::collections::HashSet<String> =
                    certified::list_known_hashes().into_iter().collect();

                let _ = tokio::process::Command::new(&py)
                    .arg(&script_path)
                    .env("CURA_NODE_URL", &node_url)
                    .env("CURA_PDB_DIR", &pdb_dir)
                    .env("CURA_CERT_DIR", &cert_dir_vina)
                    .env("CURA_CERT_MAX", "50")
                    .output()
                    .await;

                if std::path::Path::new("scripts/enrich_pubchem_zinc.py").exists() {
                    let _ = tokio::process::Command::new(&py)
                        .arg("scripts/enrich_pubchem_zinc.py")
                        .output()
                        .await;
                }

                let after = certified::list_known_hashes();
                let new_hashes: Vec<String> = after
                    .into_iter()
                    .filter(|h| !before.contains(h))
                    .collect();
                if !new_hashes.is_empty() {
                    let items = certified::load_items_by_hashes(&new_hashes);
                    let n = items.len();
                    for item in items {
                        hub_vina.broadcast(p2p::P2pMsg::NewCertified { item });
                    }
                    if n > 0 {
                        tracing::info!("Broadcasted {n} newly certified discoveries to P2P network");
                    }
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
