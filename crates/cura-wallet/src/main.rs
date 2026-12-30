use std::path::PathBuf;

use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand};
use cura_core::{format_cura, MAINNET_CHAIN_ID, MIN_TX_FEE_MOL, MOL_PER_CURA, TESTNET_CHAIN_ID, TxPayload};
use cura_wallet::{
    build_signed_tx_for_chain, generate_new_wallet, load_keystore, restore_wallet, save_keystore,
    unlock_keystore,
};

#[derive(Parser)]
#[command(name = "cura-wallet", about = "CuraHash (CURA) Secure CLI Wallet")]
struct Cli {
    #[arg(long, default_value = "wallet.keystore")]
    keystore: PathBuf,
    #[arg(long, default_value = "http://127.0.0.1:8352")]
    node: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Generate a new 24-word BIP39 seed and encrypted keystore
    New {
        #[arg(long)]
        password: String,
    },
    /// Restore a wallet from a 24-word BIP39 mnemonic
    Restore {
        #[arg(long)]
        mnemonic: String,
        #[arg(long)]
        password: String,
    },
    /// Print the public cura1... address from the keystore
    Address,
    /// Query balance and nonce from a CuraHash node
    Balance {
        #[arg(long)]
        address: Option<String>,
    },
    /// Send CURA to a recipient address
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
    },
}

async fn rpc_call(node: &str, method: &str, params: serde_json::Value) -> Result<serde_json::Value> {
    let client = reqwest::Client::new();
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
        .json()
        .await?;
    if let Some(err) = resp.get("error").filter(|v| !v.is_null()) {
        return Err(anyhow!("RPC error: {err}"));
    }
    Ok(resp["result"].clone())
}

async fn detect_chain_id(node: &str) -> u32 {
    if let Ok(info) = rpc_call(node, "getinfo", serde_json::json!({})).await {
        if info["testnet"].as_bool().unwrap_or(false) {
            return TESTNET_CHAIN_ID;
        }
    }
    MAINNET_CHAIN_ID
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::New { password } => {
            let (words, ks) = generate_new_wallet(&password)?;
            save_keystore(&cli.keystore, &ks)?;
            println!("Created encrypted keystore: {}", cli.keystore.display());
            println!("Address : {}", ks.address);
            println!("24-WORD RECOVERY PHRASE (WRITE DOWN & KEEP OFFLINE):");
            println!("{words}");
        }
        Cmd::Restore { mnemonic, password } => {
            let ks = restore_wallet(&mnemonic, &password)?;
            save_keystore(&cli.keystore, &ks)?;
            println!("Restored encrypted keystore: {}", cli.keystore.display());
            println!("Address : {}", ks.address);
        }
        Cmd::Address => {
            let ks = load_keystore(&cli.keystore)?;
            println!("{}", ks.address);
        }
        Cmd::Balance { address } => {
            let addr = match address {
                Some(a) => a,
                None => load_keystore(&cli.keystore)?.address,
            };
            let res = rpc_call(&cli.node, "getaccount", serde_json::json!({ "address": addr })).await?;
            let bal = res["balance_mol"].as_u64().unwrap_or(0);
            let nonce = res["nonce"].as_u64().unwrap_or(0);
            println!("Address : {addr}");
            println!("Balance : {} ({bal} mol)", format_cura(bal));
            println!("Nonce   : {nonce}");
        }
        Cmd::Send { to, amount, password, fee_mol } => {
            let ks = load_keystore(&cli.keystore)?;
            let sk = unlock_keystore(&ks, &password)?;
            let acct = rpc_call(&cli.node, "getaccount", serde_json::json!({ "address": ks.address })).await?;
            let nonce = acct["nonce"].as_u64().unwrap_or(0);
            let amount_mol = (amount * (MOL_PER_CURA as f64)).round() as u64;
            let chain_id = detect_chain_id(&cli.node).await;
            let tx = build_signed_tx_for_chain(chain_id, &sk, nonce, fee_mol, TxPayload::Transfer { to, amount_mol });
            let res = rpc_call(&cli.node, "sendrawtransaction", serde_json::json!({ "tx": tx })).await?;
            println!("Broadcast OK: {}", serde_json::to_string_pretty(&res)?);
        }
        Cmd::CampaignNew { target_id, name, disease, pdb, deposit, min_affinity_mkcal, password } => {
            let ks = load_keystore(&cli.keystore)?;
            let sk = unlock_keystore(&ks, &password)?;
            let acct = rpc_call(&cli.node, "getaccount", serde_json::json!({ "address": ks.address })).await?;
            let nonce = acct["nonce"].as_u64().unwrap_or(0);
            let deposit_mol = (deposit * (MOL_PER_CURA as f64)).round() as u64;
            let pocket_seed = *blake3::hash(format!("CURA_CAMPAIGN:{target_id}:{pdb}:{name}").as_bytes()).as_bytes();
            let chain_id = detect_chain_id(&cli.node).await;
            let tx = build_signed_tx_for_chain(
                chain_id,
                &sk,
                nonce,
                MIN_TX_FEE_MOL,
                TxPayload::SubmitCampaign {
                    target_id,
                    name,
                    disease,
                    pdb_reference: pdb,
                    pocket_seed_hex: hex::encode(pocket_seed),
                    min_affinity_mkcal,
                    deposit_mol,
                },
            );
            let res = rpc_call(&cli.node, "sendrawtransaction", serde_json::json!({ "tx": tx })).await?;
            println!("Campaign submitted: {}", serde_json::to_string_pretty(&res)?);
        }
        Cmd::CampaignVote { target_id, weight, password } => {
            let ks = load_keystore(&cli.keystore)?;
            let sk = unlock_keystore(&ks, &password)?;
            let acct = rpc_call(&cli.node, "getaccount", serde_json::json!({ "address": ks.address })).await?;
            let nonce = acct["nonce"].as_u64().unwrap_or(0);
            let weight_mol = (weight * (MOL_PER_CURA as f64)).round() as u64;
            let chain_id = detect_chain_id(&cli.node).await;
            let tx = build_signed_tx_for_chain(chain_id, &sk, nonce, MIN_TX_FEE_MOL, TxPayload::VoteCampaign { target_id, weight_mol });
            let res = rpc_call(&cli.node, "sendrawtransaction", serde_json::json!({ "tx": tx })).await?;
            println!("Vote submitted: {}", serde_json::to_string_pretty(&res)?);
        }
        Cmd::SignOffline { to, amount, nonce, password } => {
            let ks = load_keystore(&cli.keystore)?;
            let sk = unlock_keystore(&ks, &password)?;
            let amount_mol = (amount * (MOL_PER_CURA as f64)).round() as u64;
            let tx = build_signed_tx_for_chain(MAINNET_CHAIN_ID, &sk, nonce, MIN_TX_FEE_MOL, TxPayload::Transfer { to, amount_mol });
            println!("{}", serde_json::to_string_pretty(&tx)?);
        }
    }
    Ok(())
}
