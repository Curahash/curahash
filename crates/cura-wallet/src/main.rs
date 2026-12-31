use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand};
use cura_core::{
    format_cura, MAINNET_CHAIN_ID, MIN_TX_FEE_MOL, MOL_PER_CURA, TESTNET_CHAIN_ID, TxPayload,
};
use cura_wallet::{
    build_signed_tx_for_chain, generate_new_wallet, load_keystore, restore_wallet, save_keystore,
    unlock_keystore,
};

/// Built-in public seed nodes (VPS dedicated wallet node first, then main node, then local node).
const DEFAULT_SEED_NODES: &[&str] = &[
    "https://wallet.curahash.be",
    "https://curahash.be",
    "http://127.0.0.1:8352",
];

#[derive(Parser)]
#[command(
    name = "cura-wallet",
    about = "CuraHash (CURA) Standalone Non-Custodial CLI Wallet (no local node required)"
)]
struct Cli {
    /// Path to encrypted keystore file
    #[arg(long, default_value = "wallet.keystore")]
    keystore: PathBuf,
    /// Node URL (or "auto" to connect to wallet.curahash.be with automatic failover & P2P peer discovery)
    #[arg(long, default_value = "auto")]
    node: String,
    /// Optional comma-separated extra failover node URLs
    #[arg(long)]
    nodes: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Generate a new 24-word BIP39 seed and encrypted keystore (100% offline)
    New {
        #[arg(long)]
        password: String,
    },
    /// Restore a wallet from a 24-word BIP39 mnemonic (100% offline)
    Restore {
        #[arg(long)]
        mnemonic: String,
        #[arg(long)]
        password: String,
    },
    /// Print the public cura1... address from the keystore (100% offline)
    Address,
    /// Show reachable CuraHash nodes (seed + P2P-discovered peers) and their height
    Nodes,
    /// Query balance (spendable >= 6 conf. + pending) and nonce from the network
    Balance {
        #[arg(long)]
        address: Option<String>,
    },
    /// Send CURA to a recipient address (signed locally, broadcast via reachable node)
    Send {
        #[arg(long)]
        to: String,
        /// Amount in CURA (e.g. 12.5)
        #[arg(long)]
        amount: f64,
        #[arg(long)]
        password: String,
        #[arg(long, default_value_t = MIN_TX_FEE_MOL)]
        fee_mol: u64,
    },
    /// Submit a new on-chain scientific protein target campaign (50% burned + 50% miner bonus)
    CampaignNew {
        #[arg(long)]
        target_id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        disease: String,
        #[arg(long)]
        pdb: String,
        /// Deposit in CURA (minimum 100 CURA)
        #[arg(long)]
        deposit: f64,
        #[arg(long, default_value_t = -4500)]
        min_affinity_mkcal: i32,
        #[arg(long)]
        password: String,
    },
    /// Vote on-chain to prioritize an active scientific disease campaign
    CampaignVote {
        #[arg(long)]
        target_id: String,
        /// Vote weight in CURA (must not exceed your balance; coins are NOT spent)
        #[arg(long)]
        weight: f64,
        #[arg(long)]
        password: String,
    },
    /// Sign a Transfer transaction offline and print raw JSON
    SignOffline {
        #[arg(long)]
        to: String,
        #[arg(long)]
        amount: f64,
        #[arg(long)]
        nonce: u64,
        #[arg(long)]
        password: String,
        /// Sign for Testnet (chain_id=2) instead of Mainnet (chain_id=1)
        #[arg(long, default_value_t = false)]
        testnet: bool,
    },
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .connect_timeout(Duration::from_secs(4))
        .user_agent("cura-wallet/0.9-standalone")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn candidate_nodes(cli: &Cli) -> Vec<String> {
    let mut list = Vec::new();
    if cli.node.eq_ignore_ascii_case("auto") {
        for s in DEFAULT_SEED_NODES {
            list.push((*s).to_string());
        }
    } else {
        list.push(cli.node.trim_end_matches('/').to_string());
    }
    if let Some(extra) = &cli.nodes {
        for item in extra.split(',') {
            let trimmed = item.trim().trim_end_matches('/');
            if !trimmed.is_empty() && !list.iter().any(|x| x == trimmed) {
                list.push(trimmed.to_string());
            }
        }
    }
    list
}

async fn rpc_call_single(
    client: &reqwest::Client,
    node: &str,
    method: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value> {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params
    });
    let resp: serde_json::Value = client
        .post(format!("{}/rpc", node.trim_end_matches('/')))
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    if let Some(err) = resp.get("error").filter(|v| !v.is_null()) {
        return Err(anyhow!("RPC error from {node}: {err}"));
    }
    Ok(resp["result"].clone())
}

/// Discover additional peer RPC URLs (`http://<peer_ip>:8352`) from any reachable seed node.
async fn discover_peer_nodes(client: &reqwest::Client, seeds: &[String]) -> Vec<String> {
    let mut discovered = Vec::new();
    for seed in seeds {
        if let Ok(res) = rpc_call_single(client, seed, "getpeers", &serde_json::json!({})).await {
            let mut items: Vec<&serde_json::Value> = Vec::new();
            for key in ["connected", "known", "peers"] {
                if let Some(arr) = res[key].as_array() {
                    items.extend(arr.iter());
                }
            }
            if let Some(arr) = res.as_array() {
                items.extend(arr.iter());
            }
            for p in items {
                let raw = p
                    .as_str()
                    .or_else(|| p["addr"].as_str())
                    .or_else(|| p["address"].as_str());
                if let Some(addr) = raw {
                    let host = addr.split(':').next().unwrap_or("").trim();
                    if !host.is_empty() && host != "127.0.0.1" && host != "0.0.0.0" {
                        let url = format!("http://{host}:8352");
                        if !seeds.iter().any(|s| s == &url) && !discovered.iter().any(|d| d == &url) {
                            discovered.push(url);
                        }
                    }
                }
            }
            if !discovered.is_empty() {
                break;
            }
        }
    }
    discovered
}

/// Call JSON-RPC with automatic failover across configured/seed nodes and P2P-discovered peers.
/// Returns `(result, used_node_url)`.
async fn rpc_call_failover(
    cli: &Cli,
    method: &str,
    params: serde_json::Value,
) -> Result<(serde_json::Value, String)> {
    let client = http_client();
    let mut nodes = candidate_nodes(cli);
    let mut last_err = anyhow!("no nodes configured");

    for node in &nodes {
        match rpc_call_single(&client, node, method, &params).await {
            Ok(val) => return Ok((val, node.clone())),
            Err(e) => {
                // If the node answered with a protocol-level RPC error (e.g. insufficient balance),
                // do not mask it by failing over to another node.
                if e.to_string().contains("RPC error from") {
                    return Err(e);
                }
                last_err = e;
            }
        }
    }

    if cli.node.eq_ignore_ascii_case("auto") {
        let extra_peers = discover_peer_nodes(&client, &nodes).await;
        for peer in extra_peers {
            nodes.push(peer.clone());
            match rpc_call_single(&client, &peer, method, &params).await {
                Ok(val) => return Ok((val, peer)),
                Err(e) => {
                    if e.to_string().contains("RPC error from") {
                        return Err(e);
                    }
                    last_err = e;
                }
            }
        }
    }

    Err(anyhow!(
        "all CuraHash nodes unreachable (tried: {}): {last_err}",
        nodes.join(", ")
    ))
}

async fn detect_chain_id(cli: &Cli) -> (u32, String) {
    if let Ok((info, node)) = rpc_call_failover(cli, "getinfo", serde_json::json!({})).await {
        let cid = if info["testnet"].as_bool().unwrap_or(false) {
            TESTNET_CHAIN_ID
        } else {
            MAINNET_CHAIN_ID
        };
        return (cid, node);
    }
    (MAINNET_CHAIN_ID, cli.node.clone())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.cmd {
        Cmd::New { password } => {
            let (words, ks) = generate_new_wallet(password)?;
            save_keystore(&cli.keystore, &ks)?;
            println!("Created encrypted keystore: {}", cli.keystore.display());
            println!("Address : {}", ks.address);
            println!("24-WORD RECOVERY PHRASE (WRITE DOWN & KEEP OFFLINE):");
            println!("{words}");
        }
        Cmd::Restore { mnemonic, password } => {
            let ks = restore_wallet(mnemonic, password)?;
            save_keystore(&cli.keystore, &ks)?;
            println!("Restored encrypted keystore: {}", cli.keystore.display());
            println!("Address : {}", ks.address);
        }
        Cmd::Address => {
            let ks = load_keystore(&cli.keystore)?;
            println!("{}", ks.address);
        }
        Cmd::Nodes => {
            let client = http_client();
            let mut nodes = candidate_nodes(&cli);
            let peers = discover_peer_nodes(&client, &nodes).await;
            nodes.extend(peers);
            println!("Checking {} CuraHash node(s)...", nodes.len());
            for node in &nodes {
                let t0 = Instant::now();
                match rpc_call_single(&client, node, "getinfo", &serde_json::json!({})).await {
                    Ok(info) => {
                        let ms = t0.elapsed().as_millis();
                        let h = info["height"].as_u64().unwrap_or(0);
                        let net = if info["testnet"].as_bool().unwrap_or(false) {
                            "testnet"
                        } else {
                            "mainnet"
                        };
                        let p = info["peers"].as_u64().unwrap_or(0);
                        println!("  [OK]   {node:<32} height={h:<7} net={net:<7} peers={p} ({ms} ms)");
                    }
                    Err(e) => {
                        println!("  [DOWN] {node:<32} ({e})");
                    }
                }
            }
        }
        Cmd::Balance { address } => {
            let addr = match address {
                Some(a) => a.clone(),
                None => load_keystore(&cli.keystore)?.address,
            };
            let (res, used_node) =
                rpc_call_failover(&cli, "getaccount", serde_json::json!({ "address": addr })).await?;
            let bal = res["balance_mol"].as_u64().unwrap_or(0);
            let spendable = res["spendable_mol"].as_u64().unwrap_or(bal);
            let pending = res["pending_total_mol"]
                .as_u64()
                .unwrap_or_else(|| res["immature_mol"].as_u64().unwrap_or(0));
            let nonce = res["nonce"].as_u64().unwrap_or(0);
            println!("Node      : {used_node}");
            println!("Address   : {addr}");
            println!("Spendable : {} ({spendable} mol, >= 6 conf.)", format_cura(spendable));
            println!("Pending   : {} ({pending} mol, < 6 conf. / mempool)", format_cura(pending));
            println!("Total     : {} ({bal} mol)", format_cura(bal));
            println!("Nonce     : {nonce}");
        }
        Cmd::Send {
            to,
            amount,
            password,
            fee_mol,
        } => {
            let ks = load_keystore(&cli.keystore)?;
            let sk = unlock_keystore(&ks, password)?;
            let (acct, _) = rpc_call_failover(
                &cli,
                "getaccount",
                serde_json::json!({ "address": ks.address }),
            )
            .await?;
            let nonce = acct["nonce"].as_u64().unwrap_or(0);
            let amount_mol = (*amount * (MOL_PER_CURA as f64)).round() as u64;
            let (chain_id, _) = detect_chain_id(&cli).await;
            let tx = build_signed_tx_for_chain(
                chain_id,
                &sk,
                nonce,
                *fee_mol,
                TxPayload::Transfer {
                    to: to.clone(),
                    amount_mol,
                },
            );
            let (res, used_node) =
                rpc_call_failover(&cli, "sendrawtransaction", serde_json::json!({ "tx": tx }))
                    .await?;
            println!("Node        : {used_node}");
            println!("Broadcast OK: {}", serde_json::to_string_pretty(&res)?);
        }
        Cmd::CampaignNew {
            target_id,
            name,
            disease,
            pdb,
            deposit,
            min_affinity_mkcal,
            password,
        } => {
            let ks = load_keystore(&cli.keystore)?;
            let sk = unlock_keystore(&ks, password)?;
            let (acct, _) = rpc_call_failover(
                &cli,
                "getaccount",
                serde_json::json!({ "address": ks.address }),
            )
            .await?;
            let nonce = acct["nonce"].as_u64().unwrap_or(0);
            let deposit_mol = (*deposit * (MOL_PER_CURA as f64)).round() as u64;
            let pocket_seed = *blake3::hash(
                format!("CURA_CAMPAIGN:{target_id}:{pdb}:{name}").as_bytes(),
            )
            .as_bytes();
            let (chain_id, _) = detect_chain_id(&cli).await;
            let tx = build_signed_tx_for_chain(
                chain_id,
                &sk,
                nonce,
                MIN_TX_FEE_MOL,
                TxPayload::SubmitCampaign {
                    target_id: target_id.clone(),
                    name: name.clone(),
                    disease: disease.clone(),
                    pdb_reference: pdb.clone(),
                    pocket_seed_hex: hex::encode(pocket_seed),
                    min_affinity_mkcal: *min_affinity_mkcal,
                    deposit_mol,
                },
            );
            let (res, used_node) =
                rpc_call_failover(&cli, "sendrawtransaction", serde_json::json!({ "tx": tx }))
                    .await?;
            println!("Node              : {used_node}");
            println!("Campaign submitted: {}", serde_json::to_string_pretty(&res)?);
        }
        Cmd::CampaignVote {
            target_id,
            weight,
            password,
        } => {
            let ks = load_keystore(&cli.keystore)?;
            let sk = unlock_keystore(&ks, password)?;
            let (acct, _) = rpc_call_failover(
                &cli,
                "getaccount",
                serde_json::json!({ "address": ks.address }),
            )
            .await?;
            let nonce = acct["nonce"].as_u64().unwrap_or(0);
            let weight_mol = (*weight * (MOL_PER_CURA as f64)).round() as u64;
            let (chain_id, _) = detect_chain_id(&cli).await;
            let tx = build_signed_tx_for_chain(
                chain_id,
                &sk,
                nonce,
                MIN_TX_FEE_MOL,
                TxPayload::VoteCampaign {
                    target_id: target_id.clone(),
                    weight_mol,
                },
            );
            let (res, used_node) =
                rpc_call_failover(&cli, "sendrawtransaction", serde_json::json!({ "tx": tx }))
                    .await?;
            println!("Node          : {used_node}");
            println!("Vote submitted: {}", serde_json::to_string_pretty(&res)?);
        }
        Cmd::SignOffline {
            to,
            amount,
            nonce,
            password,
            testnet,
        } => {
            let ks = load_keystore(&cli.keystore)?;
            let sk = unlock_keystore(&ks, password)?;
            let amount_mol = (*amount * (MOL_PER_CURA as f64)).round() as u64;
            let chain_id = if *testnet {
                TESTNET_CHAIN_ID
            } else {
                MAINNET_CHAIN_ID
            };
            let tx = build_signed_tx_for_chain(
                chain_id,
                &sk,
                *nonce,
                MIN_TX_FEE_MOL,
                TxPayload::Transfer {
                    to: to.clone(),
                    amount_mol,
                },
            );
            println!("{}", serde_json::to_string_pretty(&tx)?);
        }
    }
    Ok(())
}
