<p align="center">
  <img src="assets/curahash_logo.svg" width="128" alt="CuraHash Logo" />
</p>

<h1 align="center">CuraHash (CURA) — MolHash-V3</h1>

<p align="center">
  <strong>Decentralized Scientific Computing for Molecular Discovery</strong><br/>
  Open-Source Proof-of-Useful-Work (PoUW) Blockchain &bull; <code>ENGINE VERSION: MOLHASH-V3</code> &bull; Every equal full node is a Solo or PPLNS pool &bull; FAIR Open Science exports
</p>

> **Scientific Honesty & Scope:** Computational predictions (`MolHash-V3`, AutoDock Vina 1.2.7, Vinardo, RDKit) are **not** proof of biological activity or medical efficacy. `CERTIFIED_IN_SILICO` means strict computational controls passed; experimental *wet-lab* validation is always required.

---

## Official Links

| Resource | URL |
|---|---|
| **Official Website** | https://curahash.be |
| **Scientific Research Explorer (3D & FAIR Exports)** | https://curahash.be/science |
| **Research Observatory (Live Real-Time Metrics)** | https://curahash.be/research-observatory |
| **Mining Pool (PPLNS & SOLO)** | https://curahash.be/pool |
| **Block Explorer & Recent Blocks** | https://curahash.be/explorer &bull; https://curahash.be/blocks |
| **Non-Custodial Web Wallet** | https://wallet.curahash.be |
| **Public Read-Only API** | https://curahash.be/api/info &bull; https://curahash.be/api/certified |
| **Official Discord Community** | https://discord.gg/QcXWVRxj5U |
| **Source Code & Releases** | https://github.com/Curahash/curahash &bull; https://github.com/Curahash/curahash/releases |
| **Zenodo Open-Science Dataset (DOI)** | https://zenodo.org/records/25829845 (`10.5281/zenodo.25829845`) |
| **Hugging Face Open Dataset** | https://huggingface.co/datasets/Aquebot/curahash-molhash-v3-insilico |

---

## 1. Architecture Overview

- **Blockchain & Equal Full Nodes (`cura-core`, `cura-node`):** Modular Rust architecture (`chainparams.rs`, `genesis.rs`, `consensus.rs`, `p2p.rs`) with `0%` team/founder/VC premine (`1%` / `210,000 CURA` capped Mainnet genesis allocation distributed strictly pro-rata to verified Testnet miners), `21,000,000 CURA` initial halving supply cap, `1 min` target block time (LWMA difficulty), P2P port `8350`, RPC/HTTP port `8352`. Every full node validates the chain, relays blocks/txs, and acts as a built-in **SOLO or PPLNS** pool with VarDiff — zero central pool dependency.
- **Proof-of-Useful-Work Engine (`cura-pouw` · `MolHash-V3`):** Deterministic fixed-point 3D molecular screening kernel exploring **68.7 billion** medicinal chemistry combinations (`MolHash-V3`, `68.7B`) bit-for-bit identically across CPUs and GPUs (NVIDIA / AMD / Intel via OpenCL).
- **Off-Chain Strict Scientific Certifier (`V3.1-holo-strict`):** Independently re-evaluates on-chain molecular candidates using **AutoDock Vina 1.2.7** (3 independent seeds), **Vinardo**, matched physicochemical **decoys**, steric clash checks (`< 2.2 Å`), and **RDKit** medicinal chemistry filters (`Lipinski`, `Veber`, `PAINS=0`, `Brenk=0`, `SA Score`).

---

## 2. Homologated V3 Scientific Target Panel (`10/10 STRUCTURAL POSITIVE CONTROLS PASSED`)

All 10 antimicrobial/antiviral target structures passed independent HOLO co-crystallized ligand redocking with **AutoDock Vina 1.2.7**, polar hydrogens, 3 independent seeds, and symmetry-corrected heavy-atom **RMSD < 2.0 Å** (validating redocking reproducibility, not biological activity of new candidates):

| PDB | Protein | Pathogen / Organism | Co-Crystallized Ligand | Cofactors | Top-1 RMSD | Status |
|---|---|---|---|---|---:|---|
| [3QGT](https://www.rcsb.org/structure/3QGT) | PfDHFR | *Plasmodium falciparum* | `CP6` | `NDP` | `0.373 Å` | `PC_PASS` |
| [7RM2](https://www.rcsb.org/structure/7RM2) | Mpro (3CLpro) | SARS-CoV-2 | `5YJ` | — | `0.713 Å` | `PC_PASS` |
| [7UT5](https://www.rcsb.org/structure/7UT5) | DHODH | *Acinetobacter baumannii* | `OBR` | `FMN` | `0.799 Å` | `PC_PASS` |
| [3G7E](https://www.rcsb.org/structure/3G7E) | DNA Gyrase B | *Staphylococcus aureus* | `B46` | — | `0.851 Å` | `PC_PASS` |
| [4K4O](https://www.rcsb.org/structure/4K4O) | DNA Gyrase B | *Escherichia coli* | `DOO` | — | `0.909 Å` | `PC_PASS` |
| [4CUZ](https://www.rcsb.org/structure/4CUZ) | FabI (enoyl-ACP red.) | *Staphylococcus aureus* | `AEW` | `NDP` | `1.350 Å` | `PC_PASS` |
| [4TZK](https://www.rcsb.org/structure/4TZK) | InhA (enoyl-ACP red.) | *Mycobacterium tuberculosis* | `641` | `NAD` | `1.510 Å` | `PC_PASS` |
| [3UHM](https://www.rcsb.org/structure/3UHM) | LpxC | *Pseudomonas aeruginosa* | `RFN` | `ZN` | `1.519 Å` | `PC_PASS` |
| [2UV0](https://www.rcsb.org/structure/2UV0) | LasR | *Pseudomonas aeruginosa* | `OHN` | — | `1.543 Å` | `PC_PASS` |
| [5MMN](https://www.rcsb.org/structure/5MMN) | DNA Gyrase B | *Escherichia coli* | `O54` | — | `1.742 Å` | `PC_PASS` |

> **Transparency Note:** This panel intentionally discloses functional redundancy across 3 DNA Gyrase B structures (`3G7E`, `4K4O`, `5MMN`) and 2 enoyl-ACP reductases (`4CUZ`, `4TZK`). `5MMN` remains in the active panel and historical archive until any replacement is formally validated.

### Multi-Disease Expansion (Season 2 HOLO Panel — `10/10 < 1.50 Å`)
- **Oncology (`ACTIVE`):** `3OG7` (BRAF V600E, `0.56 Å`), `2HYY` (BCR-ABL1, `0.78 Å`), `3ERT` (ERα, `1.16 Å`), `5DS3` (PARP1, `1.46 Å`).
- **Alzheimer's (`ACTIVE`):** `4EY7` (AChE Donepezil, `0.50 Å`), `4EY6` (AChE Galantamine, `0.77 Å`), `2ZJM` (BACE1, `1.15 Å`).
- **Parkinson's (`ACTIVE`):** `4A79` (MAO-B, `0.73 Å`), `3PBL` (Dopamine D3R, `1.27 Å`), `2V5Z` (MAO-B Safinamide, `1.39 Å`).
- **Planned Future Programs (`PLANNED`):** ALS (SLA), Huntington's Disease, Rare Diseases.

---

## 3. Scientific Status Nomenclature

| Status | Meaning |
|---|---|
| `CHEM_VALID` / `FILTER_VALID` | Valid canonical SMILES + RDKit medicinal chemistry filters (`Lipinski`, `Veber`, `PAINS=0`, `Brenk=0`, `SA Score`). |
| `TARGET_VALID` / `PC_PASS` | Prepared PDB receptor with polar hydrogens & cofactors + positive control redocking `< 2.0 Å`. |
| `DOCK_PASS` / `VINARDO_PASS` / `DECOY_PASS` / `GEOMETRY_PASS` | Multi-seed Vina 1.2.7 + Vinardo + matched decoys enrichment + 0 steric clashes (`< 2.2 Å`). |
| `CERTIFIED_IN_SILICO` | All strict computational checks passed (**not** proof of biological activity). |
| `EXPERIMENTALLY_CONFIRMED` | Reserved exclusively for independently verified wet-lab biological assays. |

---

## 4. Quick Start — Mining & Connecting to Public Testnet V3

### 1. Download `curahash v1.2.1` (Linux x86_64 GPU/CPU — audited & SLSA-attested)
```bash
wget https://github.com/Curahash/curahash/releases/download/v1.2.1/curahash-linux-x86_64.tar.gz
tar -xzf curahash-linux-x86_64.tar.gz
cd curahash-linux-x86_64
```

### 2. Connect a Worker (PPLNS or SOLO)
```bash
# PPLNS Pool Mode (replace with your cura1... wallet address from https://wallet.curahash.be)
./cura-miner --node https://curahash.be --address cura1YOUR_ADDRESS --worker rig1 --gpu

# SOLO Mode
./cura-miner --node https://curahash.be --address cura1YOUR_ADDRESS --worker rig1 --mode solo --gpu
```

### 3. Verify Engine Version & Contributions
- **Engine Version:** `curl -s https://curahash.be/api/info | jq '{height, algorithm, active_season}'`
- **Your Worker & Shares:** https://curahash.be/pool (or `https://curahash.be/miner?addr=cura1YOUR_ADDRESS`)
- **Scientific Results & Exports:** https://curahash.be/science &bull; https://curahash.be/research-observatory

---

## 5. Autonomous Full Node & Independent Pool Operators

Every `cura-node` is a **100% autonomous equal peer** (P2P node + built-in SOLO/PPLNS pool + web explorer + local AutoDock Vina/RDKit certifier):

- **Autonomous local certification:** on startup, `cura-node` automatically provisions a local Python environment (`<datadir>/venv_vina` with `rdkit`, `vina`, `meeko`), downloads any missing PDB receptors from RCSB, certifies local discoveries every 5 minutes, and **gossips newly certified discoveries (`.SDF` + metadata) to all P2P peers** (set `CURA_AUTO_VINA=0` to disable local certification while keeping P2P sync).
- **Zero protocol / creator tax (`0%` dev fee):** `--pool-fee-address` is empty by default (`0%` fee, `--pool-mode solo`). Independent pool operators configure their **own** fee rate (`--pool-fee-bps`, e.g. `100` = `1%`, capped at `10%`) and their **own** payout address:

```bash
git clone https://github.com/Curahash/curahash.git
cd curahash
cargo build --release --bin cura-node
cargo test --workspace

# Run an autonomous SOLO node (0% fee, built-in Vina + P2P certified sync)
./target/release/cura-node --testnet --datadir ./data --rpc-listen 0.0.0.0 --rpc-port 8352

# Or run an independent PPLNS pool with your own fee & address (0% to CuraHash creator)
./target/release/cura-node --testnet --datadir ./data --rpc-listen 0.0.0.0 --rpc-port 8352 \
  --pool-mode pplns --pool-fee-bps 100 --pool-fee-address cura1_YOUR_OWN_POOL_ADDRESS
```

---

## License

Open-source under the repository license. Scientific outputs (`.SDF`, FAIR JSON, CSV) are released openly for academic and laboratory verification.

---

## External Pool / Exchange Daemon Mode (`--no-pool`)

Large third-party mining pools (2Miners, HeroMiners, MiningCore, WoolyPooly) and exchanges can run `cura-node` as a **pure blockchain daemon** without activating the built-in pool:

```bash
./cura-node --testnet --no-pool --datadir /var/lib/curahash --rpc-listen 127.0.0.1 --rpc-port 8352
```

Standard JSON-RPC endpoints exposed on `/rpc`:

| Method | Purpose |
|---|---|
| `getblocktemplate` | Returns full block template (`header`, `transactions`, `coinbase_payouts` 100% to pool `address`, `target`, `difficulty`) |
| `submitblock` | Validates and propagates a mined block to the P2P network |
| `validateaddress` | Validates a Bech32m `cura1...` address |
| `getaccount` / `getbalance` | Returns `balance_mol`, `spendable_mol` (≥ 6 confirmations), `immature_mol` (< 6 conf.), and `nonce` |
| `sendrawtransaction` | Broadcasts a signed transaction (for automated pool/exchange payouts) |
| `getinfo` / `getblock` / `getblockhash` | Chain tip, difficulty, block data, and confirmations |

---

## Standalone Wallet (No Full Node Required)

Users who do not want to run a full node can manage funds independently:

- **Web Wallet (non-custodial, client-side AES-256-GCM + Ed25519):** [https://wallet.curahash.be](https://wallet.curahash.be)
- **Standalone CLI Wallet (`cura-wallet`):** connects to any public node via `--node`:
  ```bash
  ./cura-wallet --node https://curahash.be --keystore my.keystore balance
  ./cura-wallet --node https://curahash.be --keystore my.keystore send --to cura1... --amount 10.0 --password "..."
  ```


### External Pool / Exchange Mode (No Built-in Pool)

> **Dedicated Package & Full RPC Integration Guide (2Miners, HeroMiners, MiningCore, Exchanges):**
> - Full Integration Guide: **[docs/EXTERNAL_POOL_INTEGRATION.md](docs/EXTERNAL_POOL_INTEGRATION.md)**
> - Pre-packaged Linux Pool Daemon tarball: **[GitHub Releases (`curahash-pool-daemon-linux-x86_64.tar.gz`)](https://github.com/Curahash/curahash/releases/latest)**
> - Standalone Multi-Node Wallet Guide & tarball: **[docs/STANDALONE_WALLET.md](docs/STANDALONE_WALLET.md)** (`curahash-wallet-linux-x86_64.tar.gz`) · Web Wallet: **[https://wallet.curahash.be](https://wallet.curahash.be)**
- **Windows x64 1-Click Node + Miner + Wallet (`cura-node.exe` + `cura-miner.exe` + `cura-wallet.exe`):** [curahash-windows-x86_64.zip](https://github.com/Curahash/curahash/releases/download/v1.2.1/curahash-windows-x86_64.zip)



## Security & Transparency Guarantee

- **100% Open-Source & Auditable:** Every line of `cura-node`, `cura-wallet`, `cura-miner`, and every scientific script (`scripts/vina_certifier.py`, `scripts/install_vina_rdkit.sh`) is plain-text open-source code you can inspect and compile yourself (`cargo build --release`).
- **Zero Hidden Downloads / Zero Auto-Installers:** `cura-node` **never** runs `pip`, `curl`, or background package downloads and **never** extracts embedded scripts to disk.
- **Strictly Opt-In Local Vina Certification:** Full nodes sync certified discoveries over P2P with pure Rust only. Operators who also want to run local AutoDock Vina + RDKit docking inspect `scripts/vina_certifier.py`, install the dependencies themselves (or via `scripts/install_vina_rdkit.sh`), and explicitly pass `--enable-local-vina`.
- **Verifiable Releases:** All pre-built tarballs ship with `SHA256SUMS.txt`.
