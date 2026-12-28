<p align="center">
  <img src="assets/curahash_logo.svg" width="128" alt="CuraHash Logo" />
</p>

<h1 align="center">CuraHash (CURA)</h1>

<p align="center">
  <strong>Open-Source Proof-of-Useful-Work (PoUW) Blockchain for Deterministic Molecular & Antibiotic Screening</strong><br/>
  Every equal full node is a Solo or PPLNS pool &bull; GPU OpenCL mining &bull; FAIR Open Science exports
</p>

---

## Official Links

| Resource | URL |
|---|---|
| **Official Website** | https://curahash.be |
| **Official Mining Pool (PPLNS & SOLO)** | https://curahash.be/pool |
| **Block Explorer & Recent Blocks** | https://curahash.be/explorer &bull; https://curahash.be/blocks |
| **Science & Lab Portal (FAIR Exports)** | https://curahash.be/science |
| **Non-Custodial Web Wallet** | https://curahash.be/wallet |
| **Exchange Listing Treasury (2% Pool Fee, On-Chain)** | https://curahash.be/api/treasury |
| **Official Discord Community** | https://discord.gg/QcXWVRxj5U |
| **Source Code & Releases** | https://github.com/Curahash/curahash &bull; https://github.com/Curahash/curahash/releases |

## Overview

**CuraHash (`CURA`)** replaces arbitrary hashing with **`MolHash-V2`**, a deterministic integer/fixed-point 3D molecular screening kernel that runs identically bit-for-bit on CPUs and GPUs (NVIDIA / AMD / Intel via OpenCL).

- **Equal Full Nodes = Built-in Pool:** Every `cura-node` validates blocks, serves a pure Crypto Explorer (`/explorer`), a Science & Lab Portal (`/science`), a non-custodial browser Web Wallet (`/wallet`), and a built-in **Solo or PPLNS** mining pool (`/pool`) with VarDiff.
- **Real Protein Targets (RCSB PDB, `CC0-1.0`):** `1VQQ` (MRSA PBP2a), `4TZK` (MDR-TB InhA), `3QGT` (Malaria PfDHFR), `3UE3` (*A. baumannii* PBP3), `3UHM` (*P. aeruginosa* LpxC).
- **Lab-Grade Chemical Space:** `1,073,741,824 (1.07 Billion)` RDKit-validated medicinal SMILES (with automated RDKit/PAINS/Brenk screening & SA-Score filtering on `/science`), secondary certification via **AutoDock Vina `1.2.7`**, 3D `.SDF` poses, FAIR `bundle.json`, and **PubChem / ZINC20** links.
- **Honest Scientific Scope:** `MolHash-V2` and AutoDock Vina are computational screening tools. Computational affinity is **not** proof of biological activity or medical efficacy; wet-lab *in vitro* validation is required.

## Benchmark Summary (AutoDock Vina 1.2.7 + EMBL-EBI ChEMBL)

| Benchmark (`4TZK` MDR-TB InhA / `CHEMBL1849`) | Mean Vina (`kcal/mol`) | Metric |
|---|---|---|
| True ChEMBL Active Inhibitors (`IC50 <= 500 nM`, `n=8`) | **`-9.67`** | **ROC-AUC = `1.000`** |
| Drug-like Negative Controls (`n=8`) | **`-6.04`** | **EF25% = `2.00x`** |
| CuraHash GPU Top Candidate (`Diaminopyrimidine`) | **`-8.66`** | PAINS/Brenk/Veber clean |

## Tokenomics & Consensus

- **Fair Launch & Transparent Listing Treasury (Option A):** `0%` premine. `2%` official pool fee on `curahash.be` is routed transparently on-chain to the public Exchange Listing Treasury (`/api/treasury`).
- **Ticker:** `CURA` (`1 CURA = 100,000,000 mol`), Bech32m addresses (`cura1...`)
- **Initial Block Reward:** `10 CURA` (~60 s target), halving every `1,051,200` blocks (`~21M` halving phase) + `0.5 CURA` tail emission
- **Chain Isolation:** `chain_id = 1` (Mainnet), `chain_id = 2` (Testnet), Ed25519 strict signatures (`CURAHASH_TX_V2`)
- **Paid Lab Campaigns:** Laboratories can submit custom PDB targets (`SubmitCampaign`, min `100 CURA` — `50%` burned, `50%` miner bonus) with optional confidentiality embargo keys.

## Quick Start (Build from Source)

```bash
cargo test --workspace
cargo build --release --workspace
```

### Run a Full Node + Built-in Pool (PPLNS or Solo)

```bash
# PPLNS Pool Node (Testnet)
./target/release/cura-node --testnet --datadir ./data_node \
  --listen 0.0.0.0 --port 8350 --rpc-listen 0.0.0.0 --rpc-port 8352 \
  --pool-mode pplns --pool-fee-address cura1...

# Solo Node (Testnet)
./target/release/cura-node --testnet --datadir ./data_solo \
  --listen 0.0.0.0 --port 8360 --rpc-listen 0.0.0.0 --rpc-port 8362 \
  --pool-mode solo --connect <PEER_IP>:8350
```

### Mine on GPU (OpenCL, Independent Per-GPU Threads)

```bash
./target/release/cura-miner --node http://127.0.0.1:8352 \
  --address cura1... --worker rig01 --devices all
```

## Exchange & Developer APIs

- `GET /api/info` — Network height, difficulty, chain status
- `GET /api/block/:id` — Block by height or block hash
- `GET /api/tx/:hash` — Transaction status (`confirmed` / `mempool`) and confirmations
- `GET /api/txs/recent` — Recent transactions for exchange indexing
- `GET /api/address/:address/txs` — Balance, nonce, transfers & coinbase payouts
- `GET /api/address/validate/:address` — Bech32m `cura1...` address validator
- `GET /api/certified.sdf` / `GET /api/certified/bundle.json` — FAIR 3D `.SDF` & JSON exports

## Status

Currently running on **Private Testnet** for stability and security validation. Public Testnet and Mainnet will not launch until validation and external audit pass.

## License

MIT License — see [LICENSE](LICENSE).

---

## Mining on HiveOS (Official Custom Miner)

![HiveOS Flight Sheet for CuraHash](docs/images/hiveos-flight-sheet.png)

![HiveOS Custom Miner Config for CuraHash](docs/images/hiveos-custom-miner-config.png)

| HiveOS Field | Value |
| :--- | :--- |
| **Miner name** | `curahash-miner-1.0.1` *(keep the exact auto-filled name from the `.tar.gz`)* |
| **Installation URL** | `https://github.com/Curahash/curahash/releases/download/hiveos-v1.0.1/curahash-miner-1.0.1-hiveos.tar.gz` |
| **Hash algorithm** | **Leave blank (`----`)** *(auto-reported by miner)* |
| **Wallet & worker template** | `%WAL%.%WORKER_NAME%` |
| **Pool URL** | `https://curahash.be` *(or `http://135.126.221.201:8352`)* |
| **Extra config arguments** | *(blank = PPLNS, or `--solo` for SOLO mode)* |

Full HiveOS guide: **[docs/HIVEOS.md](docs/HIVEOS.md)**
