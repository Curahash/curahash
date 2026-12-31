# CuraHash (CURA) — Independent Pool & Exchange Integration Guide

This guide is designed for **external mining pool operators** (e.g. 2Miners, HeroMiners, MiningCore, private Stratum pools) and **exchanges** who want to run a **pure CuraHash full node daemon** without using the built-in pool.

> **Zero Dev Tax / Full Operator Sovereignty:** CuraHash has **0% protocol dev tax**. External pools keep 100% control over their own payout address, share accounting (PPLNS / PROP / SOLO), fee structure, and payout cadence.

---

## 1. Quick Start — Pre-Packaged Pool Daemon (Linux x86_64)

Download the dedicated **Pool Daemon package** from the [GitHub Releases](https://github.com/Curahash/curahash/releases) page:

```bash
curl -LO https://github.com/Curahash/curahash/releases/latest/download/curahash-pool-daemon-linux-x86_64.tar.gz
tar -xzf curahash-pool-daemon-linux-x86_64.tar.gz
cd curahash-pool-daemon-linux-x86_64
./start-pool-daemon.sh --testnet
```

Or build from source (Rust 1.80+):

```bash
git clone https://github.com/Curahash/curahash.git
cd curahash
cargo build --release -p cura-node -p cura-wallet
./target/release/cura-node --testnet --no-pool \
  --datadir /var/lib/curahash-pool \
  --listen 0.0.0.0 --port 8350 \
  --connect 94.104.195.130:8350 \
  --rpc-listen 127.0.0.1 --rpc-port 8352
```

### What `--no-pool` Does

- Disables the built-in SOLO/PPLNS pool (`submitshare` returns an explicit error directing callers to `getblocktemplate` + `submitblock`).
- Keeps full **P2P block & transaction sync** (port `8350` TCP), **consensus validation**, **MolHash-V3 PoUW verification**, and the **JSON-RPC 2.0 API** (`127.0.0.1:8352/rpc`) active.
- Keeps the RPC bound to `127.0.0.1` so only your local pool engine / payout service can call it.

---

## 2. Network & Consensus Parameters

| Parameter | Testnet V3 (Active) | Mainnet (Upcoming) |
|---|---|---|
| **Chain ID** | `2` | `1` |
| **Address Format** | Bech32m (`cura1...`) | Bech32m (`cura1...`) |
| **Signature / Hash** | Ed25519 / BLAKE3 | Ed25519 / BLAKE3 |
| **PoUW Algorithm** | MolHash-V3 (68.7B chemical space) | MolHash-V3 |
| **Target Block Time** | `60 s` (LWMA-45) | `60 s` (LWMA-45) |
| **Base Units** | `1 CURA = 100,000,000 mol` (`1e8`) | `1 CURA = 100,000,000 mol` (`1e8`) |
| **Initial Block Reward** | `10 CURA` (`1,000,000,000 mol`) | `10 CURA` (`1,000,000,000 mol`) |
| **Min Spend Confirmations** | **`6` confirmations** (`MIN_SPEND_CONFIRMATIONS = 6`) | **`6` confirmations** |
| **Min TX Fee** | `0.0001 CURA` (`10,000 mol`) | `0.0001 CURA` (`10,000 mol`) |
| **P2P Seed Nodes** | `94.104.195.130:8350`, `135.126.221.201:8350` | Published at Mainnet launch |

---

## 3. JSON-RPC 2.0 API Reference (`POST http://127.0.0.1:8352/rpc`)

All calls use standard JSON-RPC 2.0 (`Content-Type: application/json`).

### 3.1 `getinfo` — Node & Chain Status

```bash
curl -s -X POST http://127.0.0.1:8352/rpc \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"getinfo","params":{}}'
```

Returns `height`, `tip_hash`, `difficulty`, `testnet`, `peers`, `mempool_size`, `circulating_mol`.

### 3.2 `validateaddress` — Validate Miner / Withdrawal Address

```bash
curl -s -X POST http://127.0.0.1:8352/rpc \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"validateaddress","params":{"address":"cura1..."}}'
```

Response:
```json
{"jsonrpc":"2.0","id":1,"result":{"address":"cura1...","hrp":"cura","isvalid":true}}
```

### 3.3 `getblocktemplate` — Fetch Mining Template (100% Coinbase to Pool)

```bash
curl -s -X POST http://127.0.0.1:8352/rpc \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"getblocktemplate","params":{"address":"cura1_YOUR_POOL_ADDRESS"}}'
```

Response fields:
- `height`, `prev_hash`, `difficulty`, `reward_mol`, `chain_id`, `testnet`
- `header` (block header template with `height`, `prev_hash`, `merkle_root`, `target_id`, `timestamp`, `difficulty`)
- `transactions` (mempool transactions included in template)
- `coinbase_payouts` (`100%` directed to your pool address)
- `target` (active protein target & pocket parameters for MolHash-V3 evaluation)

### 3.4 `submitblock` — Submit Solved Block

Once your Stratum/pool miner finds a valid `nonce` meeting `header.difficulty`, submit the solved block:

```bash
curl -s -X POST http://127.0.0.1:8352/rpc \
  -H 'Content-Type: application/json' \
  -d '{
    "jsonrpc":"2.0",
    "id":1,
    "method":"submitblock",
    "params":{
      "header": { ... },
      "transactions": [ ... ],
      "coinbase_payouts": [ ... ]
    }
  }'
```

The node verifies the MolHash-V3 proof, consensus rules, and immediately propagates the block to all P2P peers.

### 3.5 `getblock` & `getblockhash` — Confirmations & Orphan Detection

```bash
curl -s -X POST http://127.0.0.1:8352/rpc \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"getblock","params":{"height":4500}}'
```

### 3.6 `getaccount` — Balance, Spendable Maturity & Nonce

```bash
curl -s -X POST http://127.0.0.1:8352/rpc \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"getaccount","params":{"address":"cura1_YOUR_POOL_ADDRESS"}}'
```

Key fields returned:
- `balance_mol` / `balance_cura` — total confirmed balance
- `spendable_mol` / `spendable_cura` — confirmed funds with **`>= 6` confirmations** (safe to spend)
- `immature_mol` / `immature_cura` — funds received in the last 5 blocks (`< 6` confirmations)
- `pending_total_mol` / `pending_total_cura` — immature + unconfirmed mempool incoming transfers
- `min_confirmations` — `6`
- `nonce` — next account nonce for outgoing transactions

### 3.7 `sendrawtransaction` — Automated Miner Payouts

Sign transactions locally with `cura-wallet` (or Ed25519 + BLAKE3 matching `CURAHASH_TX_V2`) and broadcast:

```bash
./cura-wallet --node http://127.0.0.1:8352 --keystore pool.keystore \
  send --to cura1_MINER_ADDRESS --amount 12.5 --password "$POOL_WALLET_PASS"
```

Or sign offline and submit via `sendrawtransaction`:

```bash
curl -s -X POST http://127.0.0.1:8352/rpc \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"sendrawtransaction","params":{"tx": { ... }}}'
```

---

## 4. Production Systemd Service

A ready-to-use unit is included in `packaging/pool-daemon/curahash-pool-daemon.service`:

```ini
[Unit]
Description=CuraHash Pure Pool Daemon (--no-pool)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=curahash
WorkingDirectory=/opt/curahash-pool-daemon
ExecStart=/opt/curahash-pool-daemon/cura-node --testnet --no-pool \
  --datadir /var/lib/curahash-pool \
  --listen 0.0.0.0 --port 8350 \
  --connect 94.104.195.130:8350 \
  --rpc-listen 127.0.0.1 --rpc-port 8352
Restart=always
RestartSec=5
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
```

---

## 5. Operator Security Checklist

1. **Firewall:** Open only TCP `8350` (P2P) to the public internet. Keep RPC `8352` bound to `127.0.0.1` (or private VPC).
2. **Confirmations:** Wait for at least **`6` confirmations** (enforced natively by the node for spending) — exchanges may require `12` confirmations for large deposits.
3. **Key Management:** Keep your pool payout keystore encrypted with a strong password and backed up offline.
4. **Support:** Reach out on [Discord](https://discord.gg/curahash) or open a GitHub issue on [Curahash/curahash](https://github.com/Curahash/curahash/issues).

## Security & Transparency Guarantee

- **100% Open-Source & Auditable:** Every line of `cura-node`, `cura-wallet`, `cura-miner`, and every scientific script (`scripts/vina_certifier.py`, `scripts/install_vina_rdkit.sh`) is plain-text open-source code you can inspect and compile yourself (`cargo build --release`).
- **Zero Hidden Downloads / Zero Auto-Installers:** `cura-node` **never** runs `pip`, `curl`, or background package downloads and **never** extracts embedded scripts to disk.
- **Strictly Opt-In Local Vina Certification:** Full nodes sync certified discoveries over P2P with pure Rust only. Operators who also want to run local AutoDock Vina + RDKit docking inspect `scripts/vina_certifier.py`, install the dependencies themselves (or via `scripts/install_vina_rdkit.sh`), and explicitly pass `--enable-local-vina`.
- **Verifiable Releases:** All pre-built tarballs ship with `SHA256SUMS.txt`.
