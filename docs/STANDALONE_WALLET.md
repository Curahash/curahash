# CuraHash (CURA) — Standalone Non-Custodial Wallet (No Node Required)

You do **not** need to run a full CuraHash node to create a wallet, receive mining rewards, check balances, or send CURA.

CuraHash provides two 100% non-custodial standalone wallet options:

---

## Option 1 — Official HTTPS Web Wallet (Instant, Zero Install)

- **URL:** **[https://wallet.curahash.be](https://wallet.curahash.be)**
- Hosted on a dedicated standalone VPS node (`wallet.curahash.be`) over HTTPS.
- Keys are generated and encrypted **100% inside your browser** (WebCrypto **Ed25519** + **AES-256-GCM**). Private keys never leave your device.
- Displays **Spendable balance (`>= 6` confirmations)** and **Pending balance (`< 6` confirmations / mempool)** separately.

---

## Option 2 — Standalone CLI Wallet (`cura-wallet`, Multi-Node Auto-Failover)

Download the pre-built standalone wallet package from [GitHub Releases](https://github.com/Curahash/curahash/releases):

```bash
curl -LO https://github.com/Curahash/curahash/releases/latest/download/curahash-wallet-linux-x86_64.tar.gz
tar -xzf curahash-wallet-linux-x86_64.tar.gz
cd curahash-wallet-linux-x86_64
```

### Automatic Multi-Node Failover & P2P Discovery

By default (`--node auto`), `cura-wallet` connects directly to:
1. **`https://wallet.curahash.be`** (dedicated VPS wallet node)
2. **`https://curahash.be`** (automatic failover)
3. **`http://127.0.0.1:8352`** (local node, if running)
4. **Any reachable P2P peer node** discovered automatically from the network via `getpeers`

You can also point to your own node(s) explicitly:

```bash
./cura-wallet --node https://my-node.example.com balance
./cura-wallet --nodes https://node1.example.com,https://node2.example.com balance
```

### Common Commands

```bash
# 1. Create a new 24-word BIP39 wallet (100% offline)
./cura-wallet --keystore my.keystore new --password "YOUR_STRONG_PASSWORD"

# 2. Restore from 24-word recovery phrase (100% offline)
./cura-wallet --keystore my.keystore restore --mnemonic "word1 word2 ... word24" --password "YOUR_STRONG_PASSWORD"

# 3. Print your public cura1... address
./cura-wallet --keystore my.keystore address

# 4. Check reachable CuraHash nodes & sync height
./cura-wallet nodes

# 5. Check Spendable (>= 6 conf.) & Pending (< 6 conf.) balance
./cura-wallet --keystore my.keystore balance

# 6. Send CURA (signed locally, broadcast via reachable node)
./cura-wallet --keystore my.keystore send --to cura1... --amount 10.0 --password "YOUR_STRONG_PASSWORD"

# 7. Sign a transaction 100% offline (air-gapped cold storage)
./cura-wallet --keystore my.keystore sign-offline --to cura1... --amount 10.0 --nonce 0 --testnet --password "YOUR_STRONG_PASSWORD"
```
