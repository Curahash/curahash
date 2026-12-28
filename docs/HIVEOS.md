# Mining CuraHash (CURA) on HiveOS

CuraHash provides an official **HiveOS Custom Miner** package (`curahash-miner`) supporting **NVIDIA, AMD, and Intel GPUs (OpenCL)** as well as CPU fallback, in both **PPLNS** and **SOLO** modes.

---

## Quick Setup (Flight Sheet)

1. **Create a Wallet in HiveOS**
   - **Coin:** `CURA` (type `CURA` and create it if not listed)
   - **Address:** your `cura1...` address (generate one at [https://curahash.be/wallet](https://curahash.be/wallet) or with `cura-wallet`)
   - **Name:** `CuraHash`

2. **Create a Flight Sheet**
   - **Coin:** `CURA`
   - **Wallet:** your `CuraHash` wallet
   - **Pool:** `Configure in miner`
   - **Miner:** `Custom` -> click **Setup Miner Config**

3. **Configure the Custom Miner**
   - **Miner name:** `curahash-miner`
   - **Installation URL:**
     ```text
     https://github.com/Curahash/curahash/releases/download/hiveos-v1.0.1/curahash-miner-1.0.1-hiveos.tar.gz
     ```
   - **Hash algorithm:** `molhash-v2` *(leave default or type `molhash-v2`)*
   - **Wallet and worker template:**
     ```text
     %WAL%.%WORKER_NAME%
     ```
   - **Pool URL:**
     - Official public pool (Europe): `https://curahash.be`
     - Backup public node (US): `http://135.126.221.201:8352`
     - Or your own local `cura-node`: `http://YOUR_NODE_IP:8352`
   - **Extra config arguments (optional):**
     - PPLNS (default): *(leave blank)*
     - SOLO mode (100% block reward to your address): `--solo`
     - Specific GPUs only: `--devices 0,1,2`
     - Larger batch size for high-end GPUs: `--batch-size 262144`

4. **Save & Apply** the Flight Sheet to your rig.

---

## Notes & Troubleshooting

- **Hashrate display in HiveOS:** CuraHash mines in **M ligands/s** (displayed as `MH/s` in HiveOS — e.g. `158.30 MH/s` = `158.30M ligands/s`), with live per-GPU hashrate, accepted/rejected shares, temperatures, and fans.
- **Compatibility:** Built against `glibc 2.31` (works on Ubuntu 20.04, 22.04, and 24.04 HiveOS images) and dynamically loads `libOpenCL.so.1` from your installed NVIDIA/AMD/Intel drivers.
- **Check live logs on the rig:**
  ```bash
  miner
  ```
  or
  ```bash
  tail -f /var/log/miner/custom/curahash-miner.log
  ```
