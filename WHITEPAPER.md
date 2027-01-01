# CuraHash Technical Whitepaper (v3.0)

**Decentralized Scientific Computing for Reproducible Molecular Discovery**  
*Proof-of-Useful-Work (PoUW) · MolHash-V3 (68.7B Chemical Space) · Autonomous AutoDock Vina 1.2.7 & RDKit Verification*

- **Protocol Version:** Public Testnet V3 (Engine `MolHash-V3`)
- **Date:** December 2026
- **Official Website:** https://curahash.be
- **Source Code (Rust, Open-Source):** https://github.com/Curahash/curahash
- **Open Scientific Dataset (CERN Zenodo DOI):** https://zenodo.org/records/25829845 (`10.5281/zenodo.25829845`)
- **Hugging Face Dataset:** https://huggingface.co/datasets/Aquebot/curahash-molhash-v3-insilico
- **Community:** https://discord.gg/QcXWVRxj5U

> **Scientific Integrity Notice:** All molecular candidates produced and certified by CuraHash carry the status `CERTIFIED_IN_SILICO`. Computational docking scores and cheminformatics filters are prioritization metrics — they do **not** constitute proof of biological activity or clinical efficacy. Independent chemical synthesis and wet-lab experimental validation are strictly required before any biomedical claim.

---

## Abstract

Conventional Proof-of-Work (PoW) blockchains expend large amounts of GPU and ASIC electrical energy evaluating cryptographic hash functions whose intermediate computations have no external utility. CuraHash introduces an open-source, Rust-based Proof-of-Useful-Work (PoUW) blockchain in which distributed GPU and CPU miners execute **bit-exact deterministic de novo molecular screening (`MolHash-V3`, 68.7 billion chemical combinations)** against crystallographic 3D protein binding pockets from the RCSB Protein Data Bank (PDB). Every block binds a deterministic molecular candidate directly into consensus via BLAKE3, while every full node independently runs off-chain 3D recertification (**AutoDock Vina 1.2.7** across 3 seeds, **Vinardo** rescoring, matched physicochemical decoys, and **RDKit** medicinal chemistry filters) and gossips only verified discoveries over P2P. CuraHash is launched with **0% team/founder/VC premine** (only a capped **1% / 210,000 CURA** Mainnet genesis allocation distributed strictly pro-rata to verified Testnet miners), **0% protocol dev tax**, and a **node-as-pool** peer-to-peer architecture where every operator can mine SOLO or run an independent PPLNS pool with no central server.

---

## 1. Motivation & Problem Statement

Early-stage drug discovery — particularly for neglected antimicrobial resistance (WHO priority pathogens), oncology, and neurodegeneration — is bottlenecked by the cost of screening ultra-large chemical spaces against 3D protein targets. Meanwhile, decentralized GPU mining networks represent an enormous pool of parallel floating-point and integer compute.

Existing attempts to bridge blockchain and science have typically suffered from one of three flaws:
1. **Centralized work distribution** (a single coordinator issues jobs and validates results, breaking decentralization).
2. **Non-deterministic floating-point physics** (GPU hardware differences prevent consensus verification).
3. **Unverified marketing claims** (presenting raw *in silico* scores as medical breakthroughs without structural controls or open data).

CuraHash addresses all three simultaneously by separating **deterministic consensus screening (`MolHash-V3`)** from **independent off-chain physical recertification (`AutoDock Vina 1.2.7 + Vinardo + RDKit`)**, while publishing every structure, score, and `.SDF` 3D pose openly under FAIR principles.

---

## 2. System Architecture & Node-as-Pool Decentralization

CuraHash eliminates the traditional separation between full nodes, mining pools, block explorers, and scientific indexers. Every `cura-node` binary is an equal, self-contained peer comprising:

| Layer | Responsibility | Implementation |
|---|---|---|
| **Consensus & Chain** | Block validation, LWMA-45 difficulty, BLAKE3 Merkle tree, Ed25519 state | `cura-core` (Rust) |
| **PoUW Engine** | Deterministic molecular generation & scoring (`MolHash-V3`, 68.7B space) | `cura-pouw` (Rust / CUDA / OpenCL) |
| **Built-In Pool** | Simultaneous SOLO (100% reward) and PPLNS (500-share window) mining | `cura-node/src/pool.rs` |
| **P2P Network** | Peer discovery, block sync, certified discovery gossip (`NewCertified`) | TCP port `8350` |
| **Autonomous Certifier** | Local Python venv (`vina`, `rdkit`, `meeko`), 3-seed docking & filtering | `scripts/vina_certifier.py` |
| **Web / REST / RPC** | Explorer, 3D Science viewer, Research Observatory, non-custodial Wallet | HTTP port `8352` |

### Zero Central Dependency & Independent Pool Fees
- **Equal Peers:** If the founding node goes offline, all remaining `cura-node` peers continue mining, validating blocks, certifying molecules, and synchronizing via `peers.json` and public seeds.
- **0% Protocol Dev Tax:** In `crates/cura-node/src/main.rs`, `--pool-fee-address` defaults to `""` (empty) and `--pool-mode` defaults to `solo`. Independent pool operators configure their own `--pool-fee-bps` (capped at `1000` bps = `10%` max) and their own payout address. The protocol never diverts fees to the creator.

---

## 3. Proof-of-Useful-Work: MolHash-V3 (68.7B Chemical Space)

Each block height deterministically selects a crystallographic protein target from the active therapeutic season (rotating every `360` blocks across homologated panels). Miners iterate over nonces on GPU (CUDA/OpenCL) or CPU:

1. **Deterministic Seed Derivation:** `seed = BLAKE3(prev_hash || merkle_root || timestamp || target_id || nonce)`.
2. **Combinatorial Scaffold Assembly (`MolHash-V3`):** Maps the seed into a `68.7 billion`-molecule medicinal chemistry space of validated drug-like scaffolds, linkers, and substituents with deterministic 3D pharmacophore scoring against the target pocket.
3. **Consensus Proof Check:** Combines the deterministic candidate digest and header commitment with the network target derived from LWMA-45 difficulty. Any peer verifies a submitted block in microseconds with bit-for-bit reproducibility across x86_64, CUDA, and OpenCL.

---

## 4. Independent Scientific Verification Pipeline

Consensus mining prioritizes promising chemical space; **scientific certification is performed strictly off-chain** by autonomous nodes using standard computational chemistry tools:

1. **Structural Positive Controls (HOLO Redocking):** Every protein target must pass crystallographic co-crystal ligand redocking with **AutoDock Vina 1.2.7** (3 independent seeds) at heavy-atom **RMSD < 2.0 Å** before its candidates are eligible for certification.
   - **Antimicrobial & Antiviral Panel (WHO Priority):** `10/10` HOLO controls passed (`0.373–1.742 Å`): `3QGT` (PfDHFR), `7RM2` (SARS-CoV-2 Mpro), `7UT5` (DHODH), `3G7E`, `4K4O`, `5MMN` (DNA Gyrase B), `4CUZ` (FabI), `4TZK` (InhA), `3UHM` (LpxC), `2UV0` (LasR).
   - **Oncology Panel:** `4/4` human targets homologated (`< 1.50 Å`): `BRAF V600E` (`3OG7`, `0.56 Å`), `BCR-ABL1` (`2HYY`, `0.78 Å`), `ERα` (`3ERT`, `1.16 Å`), `PARP1` (`5DS3`, `1.46 Å`).
   - **Neurodegeneration Panels:** `3/3` Alzheimer's targets (`AChE 4EY7`, `4EY6`, `BACE1`) + `3/3` Parkinson's targets homologated.
2. **Multi-Stage Candidate Certification:**
   - `CHEM_VALID`: Canonical SMILES and RDKit valence verification.
   - `FILTER_VALID`: Medicinal chemistry filters (`PAINS = 0`, `Brenk = 0`, Lipinski Rule of 5, Veber, Synthetic Accessibility Score).
   - `DOCK_PASS` + `VINARDO_PASS`: 3-seed AutoDock Vina 1.2.7 docking + independent Vinardo rescoring.
   - `DECOY_PASS` + `GEOMETRY_PASS`: Significant margin over matched physicochemical decoys and zero steric clashes (`< 2.2 Å`).
3. **P2P Certified Discovery Gossip:** Nodes persist verified entries (`index.json` + `<ligand_hash>.sdf`) and broadcast only validated discoveries (`GetCertified`, `CertifiedBatch`, `NewCertified`) with strict structural and sanity validation on receipt.
4. **Scientific Status Separation:** No automated software pipeline can ever assign `EXPERIMENTALLY_CONFIRMED`; that label is reserved exclusively for independent peer-reviewed wet-lab assays.

---

## 5. Consensus Rules & Cryptography

All consensus parameters are defined in `crates/cura-core/src/chainparams.rs` and `consensus.rs`:

| Parameter | Verified Value | Code Reference |
|---|---|---|
| **Address Format** | Bech32m (`cura1...`) | `ADDRESS_HRP = "cura"` |
| **Signature Scheme** | Ed25519 (`CURAHASH_TX_V2`) | Browser WebCrypto / Rust `ed25519-dalek` |
| **Hash & Merkle Tree** | BLAKE3 (`CURAHASH_COINBASE_V1`) | `compute_merkle_root()` |
| **Target Block Time** | `60 seconds` | `TARGET_BLOCK_TIME_SECS = 60` |
| **Difficulty Algorithm** | LWMA-45 (clamped `[0.5×, 2.0×]` per block) | `LWMA_WINDOW = 45`, `next_difficulty()` |
| **Max Future Drift** | `7,200 seconds` (2 hours) | `MAX_FUTURE_BLOCK_TIME_SECS = 7200` |
| **Max Transactions / Block** | `2,000` | `MAX_TXS_PER_BLOCK = 2000` |
| **Minimum TX Fee** | `0.0001 CURA` (`10,000 mol`) | `MIN_TX_FEE_MOL = 10_000` |
| **Network Chain IDs** | Mainnet = `1` · Testnet = `2` | `MAINNET_CHAIN_ID`, `TESTNET_CHAIN_ID` |
| **Default Ports** | P2P `8350` · HTTP/RPC `8352` | `DEFAULT_P2P_PORT`, `DEFAULT_RPC_PORT` |

---

## 6. Tokenomics & Monetary Policy

CuraHash follows a strictly transparent **fair-launch** monetary model:

- **Team / Founder / VC Premine:** **`0 CURA` (`0%`)** — `PREMINE_MOL = 0`; zero creator, team, or investor coins are minted at genesis.
- **Testnet Miner Genesis Allocation:** Capped at **`1%` (`210,000 CURA`, `TESTNET_REWARD_GENESIS_CAP_CURA`)** of the 21M initial halving supply, written directly into the Mainnet genesis state strictly pro-rata to verified Testnet V3 miners from the public snapshot announced 72h in advance (see Section 7).
- **Smallest Unit:** `1 CURA = 100,000,000 mol` (`8` decimal places).
- **Initial Block Subsidy:** `10.00000000 CURA` per block (`INITIAL_BLOCK_REWARD_MOL`).
- **Halving Schedule:** Every **`1,051,200` blocks** (~`2 years` at 60 s/block), cutting the subsidy by 50%:
  - Years 0–2 (Blocks `1 – 1,051,200`): `10.0 CURA / block` (`10,512,000 CURA`)
  - Years 2–4 (Blocks `1,051,201 – 2,102,400`): `5.0 CURA / block` (`5,256,000 CURA`)
  - Years 4–6: `2.5 CURA / block` (`2,628,000 CURA`)
  - Years 6–8: `1.25 CURA / block` (`1,314,000 CURA`)
  - Years 8–10: `0.625 CURA / block` (`657,000 CURA`)
- **Initial Supply Phase Target:** **`21,000,000 CURA`** (`INITIAL_SUPPLY_CAP_CURA`), followed by a permanent **`0.5 CURA / block` tail emission** (`TAIL_EMISSION_MOL`) to guarantee long-term network security and continuous molecular screening.
- **On-Chain Research Campaigns (Deflationary Mechanism):** Laboratories and institutions may submit custom PDB protein targets on-chain with a minimum deposit of **`100 CURA`** (`MIN_CAMPAIGN_DEPOSIT_MOL`): **`50%` is permanently burned** (deflationary) and **`50%` is distributed as a bonus** to miners discovering top candidates.

---

## 7. Testnet V3 to Mainnet Transition

To reward early GPU testers and node operators fairly without carrying test history onto Mainnet:

1. **Clean Mainnet Genesis (`#0`):** Mainnet launches on a clean chain (`MAINNET_CHAIN_ID = 1`) starting from block `#0`.
2. **Transparent Snapshot:** Announced **72 hours in advance** (at `20,000` Testnet V3 blocks or January 27, 2027).
3. **1:1 Pro-Rata Carryover (Capped at 1%):** Testnet V3 miner balances are written directly into the Mainnet Genesis state up to a hard cap of **`210,000 CURA` (`1%` of the 21M initial supply)** — testers keep the exact same `cura1...` address and keystore `.json` file with zero manual claim process.
4. **Open Scientific Continuity:** All `CERTIFIED_IN_SILICO` molecules, 3D `.SDF` poses, and FAIR JSON bundles discovered during Testnet V3 remain permanently archived on Zenodo (`10.5281/zenodo.25829845`), Hugging Face, and the Scientific Explorer.

---

## 8. Security Model & Non-Custodial Wallet

- **Browser-Side Cryptography:** The official Web Wallet (`/wallet`) generates Ed25519 keys, encrypts keystores with **AES-256-GCM** (WebCrypto `crypto.subtle`), and signs transactions locally (`CURAHASH_TX_V2`). Private keys never leave the user's device.
- **P2P Validation:** Certified discovery messages are strictly bounded in size, hash-verified (`64`-char lowercase hex SHA-256), and sanity-checked against physical Vina energy ranges before storage or re-gossip.
- **Timestamp & Difficulty Protection:** LWMA-45 clamps inter-block solve times to `[1 s, 360 s]` and bounds per-block difficulty steps to `[0.5×, 2.0×]`, mitigating time-warp and sudden-hashrate oscillation attacks.

---

## 9. Open Science, FAIR Data & Reproducibility

Every certified candidate published by CuraHash includes:
- Canonical SMILES, InChIKey, molecular weight, LogP, TPSA, HBD/HBA, rotatable bonds, SA Score, PAINS/Brenk flags.
- 3D docked coordinates in standard `.SDF` format alongside the exact RCSB PDB receptor ID and binding box.
- Multi-seed AutoDock Vina 1.2.7 affinity, Vinardo rescore, and matched decoy z-score.
- Open bulk exports via REST (`/api/certified`, `/api/certified.sdf`, `/api/certified/bundle.json`), CERN Zenodo DOI (`10.5281/zenodo.25829845`), and Hugging Face (`Aquebot/curahash-molhash-v3-insilico`).

---

## 10. Roadmap

- **Phase 1 (Completed):** Rust blockchain core (`cura-core`), CUDA/OpenCL GPU miner (`MolHash-V3`), non-custodial Ed25519 Web Wallet, built-in SOLO/PPLNS pool.
- **Phase 2 (Active — Public Testnet V3):** Autonomous node-as-pool with automatic local AutoDock Vina 1.2.7 + RDKit setup, P2P certified discovery gossip, 20 homologated PDB targets (Antimicrobial, Oncology, Alzheimer's, Parkinson's), Zenodo DOI & Hugging Face FAIR archives.
- **Phase 3 (Pre-Mainnet):** External security review, final Testnet V3 snapshot (`20,000` blocks / Jan 27, 2027), `Mainnet v1.0` release.
- **Phase 4 (Mainnet & Academic Partnerships):** Mainnet launch (`Chain ID 1`), open wet-lab validation collaborations with independent university laboratories, and on-chain custom PDB research campaigns.
