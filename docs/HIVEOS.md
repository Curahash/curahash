# Mining CuraHash (CURA) on HiveOS

CuraHash provides an official **HiveOS Custom Miner** package (`curahash-miner`) supporting **NVIDIA, AMD, and Intel GPUs (OpenCL)** as well as CPU fallback, in both **PPLNS** and **SOLO** modes.

---

## Step 1 — Create the Flight Sheet in HiveOS

![HiveOS Flight Sheet for CuraHash](images/hiveos-flight-sheet.png)

1. **Coin:** `CURA` *(type `CURA` and create it if not listed)*
2. **Wallet:** your `cura1...` address *(generate one at [https://curahash.be/wallet](https://curahash.be/wallet))*
3. **Pool:** `Configure in miner`
4. **Miner:** `Custom` → click **Setup Miner Config**

---

## Step 2 — Fill in the Custom Miner Config

![HiveOS Custom Miner Config for CuraHash](images/hiveos-custom-miner-config.png)

### Copy-Paste Values (HiveOS Flight Sheet)

| HiveOS Field | Value to Paste |
| :--- | :--- |
| **Miner name** | `curahash-miner-1.0.1` *(keep the exact auto-filled name from the `.tar.gz`)* |
| **Installation URL** | `https://github.com/Curahash/curahash/releases/download/hiveos-v1.0.1/curahash-miner-1.0.1-hiveos.tar.gz` |
| **Hash algorithm** | **Leave blank (`----`)** *(auto-reported by miner)* |
| **Wallet and worker template** | `%WAL%.%WORKER_NAME%` |
| **Pool URL** | `https://curahash.be` *(US backup: `http://135.126.221.201:8352` or your local `http://IP:8352`)* |
| **Pass** | *(leave blank)* |
| **Extra config arguments** | *(blank = PPLNS)* · `--solo` *(SOLO mode)* · `--devices 0,1` · `--batch-size 131072` |

```text
Miner name:                 curahash-miner
Installation URL:           https://github.com/Curahash/curahash/releases/download/hiveos-v1.0.1/curahash-miner-1.0.1-hiveos.tar.gz
Hash algorithm:             molhash-v2
Wallet and worker template: %WAL%.%WORKER_NAME%
Pool URL:                   https://curahash.be
Extra config arguments:     --batch-size 131072
```

Click **Apply Changes** → **Create Flight Sheet** → apply to your rig.

---

## Notes & Troubleshooting

- **Hashrate display in HiveOS:** CuraHash mines in **M ligands/s** (shown as `MH/s` in HiveOS — e.g. `158.30 MH/s` = `158.30M ligands/s`) with live per-GPU hashrates, temperatures, fans, and accepted/rejected shares.
- **Universal compatibility:** Compiled against `GLIBC >= 2.30` (works on Ubuntu 20.04, 22.04, and 24.04 HiveOS images) and dynamically loads `libOpenCL.so.1` from your GPU drivers.
- **Live rig logs:** run `miner` or `tail -f /var/log/miner/custom/curahash-miner.log`.
