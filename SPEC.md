# CuraHash (`CURA`) — Open-Source Proof-of-Useful-Work Blockchain for Molecular Drug Discovery

## Vision
CuraHash (`CURA`) is a fair-launch, open-source Layer-1 Proof-of-Useful-Work (PoUW) blockchain where GPU/CPU miners perform **deterministic molecular ligand-receptor affinity screening** for antibiotic resistance & rare-disease protein targets. Every mined block publishes verifiable, open-source top molecular candidates alongside cryptographic proof of work, with **< 100 ms block verification** (no multi-hour GPU replay).

## Tokenomics & Consensus Parameters
- **Name / Ticker**: CuraHash / `CURA`
- **Address prefix**: `cura1...` (Bech32m over Ed25519 public key hash)
- **Base unit**: `1 CURA = 100_000_000` `mol` (8 decimals)
- **Max Supply (initial phase)**: `21_000_000 CURA` (`0%` pre-mine, `0%` ICO, `100%` fair launch)
- **Block time target**: `60` seconds
- **Difficulty adjustment**: LWMA (Linearly Weighted Moving Average, window `45` blocks)
- **Block reward schedule**:
  - Initial reward: `20 CURA` (`2_000_000_000 mol`) per block
  - Halving interval: every `1_051_200` blocks (~2 years)
  - Tail emission: `0.5 CURA` (`50_000_000 mol`) per block once halving drops below `0.5 CURA`
- **On-Chain Utility**:
  1. `Transfer` transactions (Ed25519 signed, UTXO or account+nonce model — use clean **Account + Nonce + State Merkle Root** model for simplicity, auditability, and native bounty/governance state).
  2. `SubmitCampaign` transactions: researchers/NGOs/community pay a CURA fee (`50%` burned + `50%` added to campaign miner bonus pool) to register a new protein target pocket (PDB ID / 3D pocket descriptor hash + target description).
  3. `VoteCampaign` transactions: holders vote on active research campaign priority (on-chain scientific governance).
  4. `SubmitCandidate` / Coinbase Proof: every block header commits to the **best molecular ligand candidate** (`ligand_smiles_seed`, `target_id`, `affinity_score_i32`, `docking_proof_hash`) discovered during that block's mining search!

## Deterministic PoUW Molecular Screening Engine (`cura-pouw`)
Must be **100% deterministic across CPU and CUDA GPUs** (fixed-point integer / quantized arithmetic so CPU verification matches GPU bit-for-bit with zero float drift!):
- **Built-in Open-Source Protein Targets (Genesis Campaigns)**:
  1. `TARGET-001`: *Staphylococcus aureus* MRSA PBP2a active site (antibiotic resistance)
  2. `TARGET-002`: *Mycobacterium tuberculosis* InhA enoyl-ACP reductase (MDR-TB)
  3. `TARGET-003`: *Plasmodium falciparum* PfDHFR (antimalarial)
  - Each target has a deterministic 3D binding-pocket grid (pharmacophore atoms: H-bond donor/acceptor, hydrophobic, electrostatic charges, steric grid — compact `< 4 MB` in RAM/VRAM!).
- **Deterministic Ligand Generation & Scoring from `(prev_hash, merkle_root, target_id, nonce)`**:
  - Expand `(prev_hash, merkle_root, target_id, nonce)` with BLAKE3 into a deterministic small-molecule fragment graph (12–28 heavy atoms, Lipinski drug-likeness compliant: MW, HBD, HBA, rotatable bonds) + 3D conformer pose inside the binding pocket.
  - Evaluate fixed-point Vina-inspired intermolecular scoring function (steric Gauss1/Gauss2 + repulsion + hydrophobic + H-bond + electrostatic interaction against the pocket grid, all in deterministic `i32`/`i64` arithmetic!).
  - Compute `docking_proof_hash = BLAKE3(header_prefix || target_id || nonce || ligand_encoding || affinity_score_i32)`.
  - **Valid PoUW Block**: `docking_proof_hash < difficulty_target` AND `affinity_score_i32 <= campaign_min_affinity_threshold` (more negative = stronger binding affinity in kcal/mol * 1000, e.g. `-7500` = `-7.5 kcal/mol`).
  - **Verification speed**: A full node verifies a block by re-scoring **ONLY the single winning `(target_id, nonce)`** in **`< 1 ms` on CPU** — zero GPU required to run a full node, zero multi-hour sync, zero VRAM OOM!
  - **GPU CUDA Acceleration (`cura-miner`)**: Evaluates thousands of candidate ligands/poses in parallel per second on any `4–6 GB` VRAM GPU (`sm_75`, `sm_86`, `sm_89`, `sm_120`), with clean multi-threaded Rust CPU fallback so it works everywhere on Linux & Windows.

## Rust Workspace Structure (`/home/aque/curahash`)
Clean, modular, MIT/Apache-2.0 open-source Rust workspace:
1. `crates/cura-core` — Block, Header, Transaction (`Transfer`, `SubmitCampaign`, `VoteCampaign`), Tokenomics, LWMA difficulty, Bech32m `cura1...` addresses, BLAKE3 Merkle tree.
2. `crates/cura-pouw` — Deterministic molecular pocket targets, fixed-point ligand generator & Vina-style affinity scorer, bit-exact CPU reference verifier, molecular candidate export (SMILES/SDF summary).
3. `crates/cura-wallet` — Secure CLI wallet (`cura-wallet`):
   - BIP39 24-word mnemonic seed generation & recovery
   - Ed25519 key derivation (`ed25519-dalek`)
   - Encrypted keystore file (`Argon2id` KDF + `AES-256-GCM`, `0600` perms, zero plaintext private keys on disk)
   - Commands: `new`, `restore`, `address`, `balance`, `send`, `campaign-new`, `campaign-vote`, `sign-offline`
4. `crates/cura-node` — Full P2P + JSON-RPC + Mining Work Server (`cura-node`):
   - Persistent storage (SQLite or sled/redb or clean append-only binary + state DB)
   - TCP P2P gossip (headers, blocks, transactions, peer discovery, `--listen`, `--port 8350`, `--connect`)
   - JSON-RPC HTTP API (`--rpc-port 8352`): `getinfo`, `getblock`, `getblockhash`, `getbalance`, `getaccount`, `sendrawtransaction`, `getcampaigns`, `getcandidates`, `getwork`, `submitblock`
   - Built-in lightweight Web Explorer served on `--explorer-port 8355` (live blocks, hashrate, campaigns, and **top discovered antibiotic/rare-disease molecular candidates** downloadable as JSON/CSV!).
5. `crates/cura-miner` — Standalone Multi-threaded CPU + optional CUDA GPU miner (`cura-miner`):
   - Connects to `cura-node` via JSON-RPC (`--node http://127.0.0.1:8352 --address cura1...`)
   - Multi-threaded CPU mining out-of-the-box + CUDA kernel (`pow/cuda/cura_docking.cu`, compiled cleanly with `nvcc` when `--features cuda` is enabled) matching the CPU fixed-point scorer bit-for-bit!
   - Live status line: hashrate (`ligands/s`), best affinity (`kcal/mol`), accepted/rejected blocks.

## Security & Quality Requirements
- 100% open-source (`LICENSE` MIT, `README.md`, `SECURITY.md`, `TOKENOMICS.md`, clean git history).
- Zero hardcoded secrets, zero `unwrap()` on untrusted network input, strict tx signature + nonce + balance + overflow checks (`checked_add`/`checked_sub`).
- Comprehensive unit + integration tests (`cargo test --workspace`) proving:
  - Wallet creation, encryption/decryption, BIP39 restore, and Ed25519 signing
  - Deterministic PoUW scoring & `< 5 ms` block verification
  - Mining blocks, difficulty adjustment, halving/tail emission math
  - `Transfer`, `SubmitCampaign` (50% burn + 50% miner bonus), and `VoteCampaign` state transitions
  - P2P sync between 2 local nodes + live mining + explorer API check.

## True Decentralization & Zero Single-Point-of-Failure P2P (`cura-node`)
Every `cura-node` is a full, equal peer — there is NO privileged "master" node:
- **Peer Discovery & Persistent Peer Book (`peers.json`)**:
  - Nodes exchange known reachable peers via `GetPeers` / `Peers` P2P gossip messages and persist them to `<datadir>/peers.json`.
  - On startup, a node connects to `--connect` peers, hardcoded/DNS seed list, AND previously learned peers from `peers.json`.
  - If any seed or peer goes offline, the node automatically maintains connections with remaining peers and retries dropped peers with backoff — the network never stalls when 1 node restarts.
- **Full Chain & Fork Resolution**:
  - Every node stores the full blockchain, validates every block header + PoUW affinity proof + transactions independently, and automatically adopts the heaviest cumulative-work valid chain (longest-work reorg).
  - Any node can serve headers/blocks to new nodes, relay transactions, serve the built-in Web Explorer, and provide mining work (`getwork`/`submitblock`) without needing any external master server.
  - Supports `--allow-solo` for local devnet/testnet bootstrap as well as multi-node P2P mainnet operation.
