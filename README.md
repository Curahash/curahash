# CuraHash (`CURA`) — Open-Source Proof-of-Useful-Work Blockchain for Molecular Drug Discovery

CuraHash (`CURA`) is a fair-launch, 100% open-source Layer-1 blockchain where miners perform **deterministic molecular ligand-receptor affinity screening (`MolHash-V1`)** on open-source antibiotic-resistance and rare-disease protein targets.

## Highlights
- **Useful Scientific Proof-of-Work (`MolHash-V1`)**: Pure fixed-point (`i32`/`i64`) Vina-inspired molecular docking + BLAKE3. Zero floating-point drift across CPU/GPU; `< 1 ms` CPU block verification (no multi-hour GPU replay!).
- **Every Node Is Equal (Zero Single Point of Failure)**: Full P2P gossip with automatic peer discovery (`GetPeers`/`Peers`), persistent `peers.json`, and cumulative-work reorg.
- **Node = Built-in Solo & PPLNS Pool + Pool Operator API**: Run `--pool-mode solo` or `--pool-mode pplns` directly inside `cura-node` with REST endpoints (`/api/pool/stats`, `/api/pool/workers`, `/api/pool/miner/:addr`) and built-in Web Explorer + CSV molecular discovery export (`/api/discoveries.csv`).
- **Secure Wallet (`cura-wallet`)**: Ed25519 keys, BIP39 24-word recovery phrase, `Argon2id + AES-256-GCM` encrypted keystore (`0600`), offline transaction signing.
- **Fair Launch Tokenomics**: `0%` pre-mine, `0%` ICO, `21,000,000 CURA` initial phase, `20 CURA/block` (60s target, LWMA difficulty), halving every 2 years (`1,051,200` blocks), `0.5 CURA/block` perpetual tail emission.
- **Real On-Chain Utility**: `SubmitCampaign` burns `50%` of the CURA deposit and funds a `50%` miner bonus pool for new disease targets; `VoteCampaign` lets CURA holders prioritize scientific targets on-chain.

## Quickstart
```bash
cargo build --release --workspace
cargo test --workspace

# 1. Create a secure encrypted wallet
./target/release/cura-wallet --keystore my.keystore new --password "strong-password"

# 2. Run an equal-peer full node + built-in PPLNS pool + web explorer
./target/release/cura-node --testnet --datadir ./data --port 8350 --rpc-port 8352 --pool-mode pplns

# 3. Mine useful molecular candidates
./target/release/cura-miner --node http://127.0.0.1:8352 --address cura1... --worker rig1
```
