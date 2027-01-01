//! Decentralized equal-peer TCP P2P gossip with automatic peer discovery & persistent peers.json.
//! Zero single point of failure: every node is identical and shares peers, blocks, and transactions.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use cura_core::{Block, Transaction};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const MAX_P2P_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONNECTED_PEERS: usize = 64;
const MAX_KNOWN_PEERS: usize = 256;
const MAX_GETCHAIN_BLOCKS: usize = 500;
const MAX_BAD_SCORE: u32 = 5;
const PEER_BAN_SECS: u64 = 600;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, RwLock};

use crate::chain::Chain;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum P2pMsg {
    Hello {
        version: u32,
        listen_addr: String,
        height: u64,
        genesis_hash: String,
    },
    GetPeers,
    Peers {
        addrs: Vec<String>,
    },
    GetChain {
        from_height: u64,
    },
    ChainBlocks {
        blocks: Vec<Block>,
    },
    NewBlock {
        block: Block,
    },
    NewTx {
        tx: Transaction,
    },
    NodeStats {
        node_id: String,
        listen_addr: String,
        active_workers: usize,
        active_miners: usize,
        pool_hashrate_lps: f64,
        height: u64,
        ts: u64,
    },
    GetCertified {
        known_hashes: Vec<String>,
    },
    CertifiedBatch {
        items: Vec<crate::certified::CertifiedItem>,
    },
    NewCertified {
        item: crate::certified::CertifiedItem,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeStatEntry {
    pub node_id: String,
    pub listen_addr: String,
    pub active_workers: usize,
    pub active_miners: usize,
    pub pool_hashrate_lps: f64,
    pub height: u64,
    pub ts: u64,
}

pub struct P2pHub {
    pub listen_addr: String,
    pub known_peers: RwLock<BTreeSet<String>>,
    pub connected_peers: RwLock<BTreeSet<String>>,
    pub network_nodes: RwLock<BTreeMap<String, NodeStatEntry>>,
    pub banned_peers: RwLock<BTreeMap<String, u64>>,
    pub gossip_tx: broadcast::Sender<P2pMsg>,
}

impl P2pHub {
    pub fn new(listen_addr: String, initial_peers: Vec<String>) -> Arc<Self> {
        let (gossip_tx, _) = broadcast::channel(256);
        let mut set = BTreeSet::new();
        for p in initial_peers {
            if !p.is_empty() && p != listen_addr {
                set.insert(p);
            }
        }
        Arc::new(Self {
            listen_addr,
            known_peers: RwLock::new(set),
            connected_peers: RwLock::new(BTreeSet::new()),
            network_nodes: RwLock::new(BTreeMap::new()),
            banned_peers: RwLock::new(BTreeMap::new()),
            gossip_tx,
        })
    }

    pub fn broadcast(&self, msg: P2pMsg) {
        let _ = self.gossip_tx.send(msg);
    }

    pub async fn peer_count(&self) -> usize {
        self.connected_peers.read().await.len()
    }

    pub async fn list_peers(&self) -> (Vec<String>, Vec<String>) {
        let conn = self.connected_peers.read().await.iter().cloned().collect();
        let known = self.known_peers.read().await.iter().cloned().collect();
        (conn, known)
    }

    /// Record a node telemetry heartbeat; returns true if newer (should be re-gossiped).
    pub async fn is_banned(&self, peer_ip: &str) -> bool {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let map = self.banned_peers.read().await;
        map.get(peer_ip).map(|&until| until > now).unwrap_or(false)
    }

    pub async fn ban_peer(&self, peer_ip: &str) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut map = self.banned_peers.write().await;
        map.retain(|_, until| *until > now);
        map.insert(peer_ip.to_string(), now + PEER_BAN_SECS);
    }

    pub async fn record_node_stats(&self, entry: NodeStatEntry) -> bool {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut map = self.network_nodes.write().await;
        map.retain(|_, v| now.saturating_sub(v.ts) <= 120);
        if let Some(prev) = map.get(&entry.node_id) {
            if entry.ts <= prev.ts {
                return false;
            }
        }
        if map.len() < 256 || map.contains_key(&entry.node_id) {
            map.insert(entry.node_id.clone(), entry);
            true
        } else {
            false
        }
    }

    pub async fn network_summary(&self) -> (usize, usize, usize, f64, Vec<NodeStatEntry>) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let map = self.network_nodes.read().await;
        let active: Vec<NodeStatEntry> = map
            .values()
            .filter(|v| now.saturating_sub(v.ts) <= 120)
            .cloned()
            .collect();
        let nodes = active.len().max(1);
        let workers: usize = active.iter().map(|v| v.active_workers).sum();
        let miners: usize = active.iter().map(|v| v.active_miners).sum();
        let hashrate: f64 = active.iter().map(|v| v.pool_hashrate_lps).sum();
        (nodes, workers, miners, hashrate, active)
    }
}

pub async fn start_p2p(
    listen_bind: String,
    hub: Arc<P2pHub>,
    chain: Arc<RwLock<Chain>>,
) -> anyhow::Result<()> {
    let listener = TcpListener::bind(&listen_bind).await?;
    tracing::info!("P2P equal-peer listener active on {listen_bind}");

    // Inbound connections task
    {
        let hub = hub.clone();
        let chain = chain.clone();
        tokio::spawn(async move {
            while let Ok((stream, addr)) = listener.accept().await {
                let peer_label = addr.to_string();
                let hub = hub.clone();
                let chain = chain.clone();
                tokio::spawn(async move {
                    let _ = handle_peer(stream, peer_label, hub, chain).await;
                });
            }
        });
    }

    // Outbound auto-reconnect + peer-book maintenance loop
    {
        let hub = hub.clone();
        let chain = chain.clone();
        tokio::spawn(async move {
            loop {
                let targets: Vec<String> = {
                    let known = hub.known_peers.read().await;
                    let conn = hub.connected_peers.read().await;
                    known.difference(&conn).cloned().collect()
                };
                for target in targets {
                    let hub = hub.clone();
                    let chain = chain.clone();
                    tokio::spawn(async move {
                        if let Ok(Ok(stream)) =
                            tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&target)).await
                        {
                            let _ = handle_peer(stream, target, hub, chain).await;
                        }
                    });
                }
                // Persist peer book regularly
                let peers_vec: Vec<String> = hub.known_peers.read().await.iter().cloned().collect();
                chain.read().await.storage.save_peers(&peers_vec);
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        });
    }

    Ok(())
}


async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R, max_bytes: usize) -> anyhow::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut limited = reader.take((max_bytes + 1) as u64);
    let n = limited.read_until(b'\n', &mut buf).await?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        anyhow::bail!("P2P message exceeded max size of {max_bytes} bytes");
    }
    while buf.last() == Some(&b'\n') || buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(String::from_utf8(buf)?))
}

fn is_valid_peer_addr(addr: &str, testnet: bool) -> bool {
    let Ok(sa) = addr.parse::<std::net::SocketAddr>() else { return false; };
    if testnet {
        return sa.port() > 0;
    }
    match sa.ip() {
        std::net::IpAddr::V4(ip) => !ip.is_loopback() && !ip.is_private() && !ip.is_unspecified() && !ip.is_link_local(),
        std::net::IpAddr::V6(ip) => !ip.is_loopback() && !ip.is_unspecified(),
    }
}

async fn send_msg(w: &mut tokio::net::tcp::OwnedWriteHalf, msg: &P2pMsg) -> anyhow::Result<()> {
    let mut line = serde_json::to_string(msg)?;
    line.push('\n');
    w.write_all(line.as_bytes()).await?;
    Ok(())
}

async fn handle_peer(
    stream: TcpStream,
    peer_id: String,
    hub: Arc<P2pHub>,
    chain: Arc<RwLock<Chain>>,
) -> anyhow::Result<()> {
    let peer_ip = peer_id
        .parse::<std::net::SocketAddr>()
        .map(|sa| sa.ip().to_string())
        .unwrap_or_else(|_| peer_id.split(':').next().unwrap_or(&peer_id).to_string());
    if hub.is_banned(&peer_ip).await {
        tracing::warn!("Dropping banned peer {peer_id}");
        return Ok(());
    }
    if hub.connected_peers.read().await.len() >= MAX_CONNECTED_PEERS {
        return Ok(());
    }
    let mut bad_score: u32 = 0;
    hub.connected_peers.write().await.insert(peer_id.clone());
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut rx = hub.gossip_tx.subscribe();

    // Send Hello + ask for peers
    {
        let c = chain.read().await;
        let hello = P2pMsg::Hello {
            version: 1,
            listen_addr: hub.listen_addr.clone(),
            height: c.height(),
            genesis_hash: c.blocks[0].header.block_hash_hex(),
        };
        let _ = send_msg(&mut write_half, &hello).await;
        let _ = send_msg(&mut write_half, &P2pMsg::GetPeers).await;
    }

    loop {
        tokio::select! {
            line_res = read_bounded_line(&mut reader, MAX_P2P_LINE_BYTES) => {
                let Ok(Some(line)) = line_res else { break; };
                let Ok(msg) = serde_json::from_str::<P2pMsg>(&line) else { continue; };
                match msg {
                    P2pMsg::Hello { listen_addr, height, genesis_hash, .. } => {
                        let (my_height, my_gen) = {
                            let c = chain.read().await;
                            (c.height(), c.blocks[0].header.block_hash_hex())
                        };
                        if genesis_hash != my_gen {
                            tracing::warn!("Peer {peer_id} has different genesis, disconnecting");
                            break;
                        }
                        if !listen_addr.is_empty() && listen_addr != hub.listen_addr {
                            hub.known_peers.write().await.insert(listen_addr);
                        }
                        if height > my_height {
                            let _ = send_msg(&mut write_half, &P2pMsg::GetChain { from_height: my_height + 1 }).await;
                        }
                        let known_hashes = crate::certified::list_known_hashes();
                        let _ = send_msg(&mut write_half, &P2pMsg::GetCertified { known_hashes }).await;
                    }
                    P2pMsg::GetPeers => {
                        let addrs: Vec<String> = hub.known_peers.read().await.iter().cloned().collect();
                        let _ = send_msg(&mut write_half, &P2pMsg::Peers { addrs }).await;
                    }
                    P2pMsg::Peers { addrs } => {
                        let testnet = chain.read().await.testnet;
                        let mut known = hub.known_peers.write().await;
                        for a in addrs.into_iter().take(64) {
                            if known.len() >= MAX_KNOWN_PEERS {
                                break;
                            }
                            if a != hub.listen_addr && is_valid_peer_addr(&a, testnet) {
                                known.insert(a);
                            }
                        }
                    }
                    P2pMsg::GetChain { from_height } => {
                        let blocks: Vec<Block> = {
                            let c = chain.read().await;
                            c.blocks
                                .iter()
                                .filter(|b| b.header.height >= from_height)
                                .take(MAX_GETCHAIN_BLOCKS)
                                .cloned()
                                .collect()
                        };
                        let _ = send_msg(&mut write_half, &P2pMsg::ChainBlocks { blocks }).await;
                    }
                    P2pMsg::ChainBlocks { blocks } => {
                        let batch_len = blocks.len();
                        if batch_len == 0 {
                            continue;
                        }
                        let mut need_next_from: Option<u64> = None;
                        let mut need_reorg_from: Option<u64> = None;
                        {
                            let mut c = chain.write().await;
                            let first_h = blocks[0].header.height;
                            if first_h == c.height() + 1 {
                                let mut appended = 0usize;
                                for b in &blocks {
                                    if b.header.height == c.height() + 1 {
                                        match c.accept_block(b.clone()) {
                                            Ok(_) => appended += 1,
                                            Err(e) => {
                                                tracing::warn!("Paginated block #{} from {peer_id} failed: {e}", b.header.height);
                                                need_reorg_from = Some(c.height().saturating_sub(crate::chain::MAX_REORG_DEPTH));
                                                break;
                                            }
                                        }
                                    }
                                }
                                if appended > 0 {
                                    tracing::info!("Paginated sync +{appended} blocks from {peer_id}, height={}", c.height());
                                    if batch_len >= MAX_GETCHAIN_BLOCKS {
                                        need_next_from = Some(c.height() + 1);
                                    }
                                }
                            } else if first_h <= c.height() {
                                match c.try_reorg(blocks) {
                                    Ok(true) => {
                                        tracing::info!("Synced heavier chain from {peer_id}, new height {}", c.height());
                                        if batch_len >= MAX_GETCHAIN_BLOCKS {
                                            need_next_from = Some(c.height() + 1);
                                        }
                                    }
                                    Ok(false) => {}
                                    Err(e) => {
                                        tracing::warn!("Rejected chain from {peer_id}: {e}");
                                        bad_score += 2;
                                    }
                                }
                            } else if first_h > c.height() + 1 {
                                need_next_from = Some(c.height() + 1);
                            }
                        }
                        if bad_score >= MAX_BAD_SCORE {
                            tracing::warn!("Banning misbehaving peer {peer_id} for {PEER_BAN_SECS}s");
                            hub.ban_peer(&peer_ip).await;
                            break;
                        }
                        if let Some(reorg_from) = need_reorg_from {
                            let _ = send_msg(&mut write_half, &P2pMsg::GetChain { from_height: reorg_from }).await;
                        } else if let Some(next_h) = need_next_from {
                            let _ = send_msg(&mut write_half, &P2pMsg::GetChain { from_height: next_h }).await;
                        }
                    }
                    P2pMsg::NewBlock { block } => {
                        let mut need_reorg_from: Option<u64> = None;
                        let mut need_next_from: Option<u64> = None;
                        {
                            let mut c = chain.write().await;
                            if block.header.height == c.height() + 1 {
                                match c.accept_block(block.clone()) {
                                    Ok(_) => {
                                        tracing::info!("Accepted P2P block #{} from {peer_id}", block.header.height);
                                        hub.broadcast(P2pMsg::NewBlock { block });
                                    }
                                    Err(e) => {
                                        tracing::warn!("P2P NewBlock #{} from {peer_id} did not connect ({e}); requesting reorg window", block.header.height);
                                        need_reorg_from = Some(c.height().saturating_sub(crate::chain::MAX_REORG_DEPTH));
                                    }
                                }
                            } else if block.header.height > c.height() + 1 {
                                need_next_from = Some(c.height() + 1);
                            }
                        }
                        if let Some(reorg_from) = need_reorg_from {
                            let _ = send_msg(&mut write_half, &P2pMsg::GetChain { from_height: reorg_from }).await;
                        } else if let Some(next_h) = need_next_from {
                            let _ = send_msg(&mut write_half, &P2pMsg::GetChain { from_height: next_h }).await;
                        }
                    }
                    P2pMsg::NewTx { tx } => {
                        let mut c = chain.write().await;
                        if let Ok((_, true)) = c.add_tx(tx.clone()) {
                            hub.broadcast(P2pMsg::NewTx { tx });
                        }
                    }
                    P2pMsg::NodeStats {
                        node_id,
                        listen_addr,
                        active_workers,
                        active_miners,
                        pool_hashrate_lps,
                        height,
                        ts,
                    } => {
                        let entry = NodeStatEntry {
                            node_id: node_id.clone(),
                            listen_addr: listen_addr.clone(),
                            active_workers,
                            active_miners,
                            pool_hashrate_lps,
                            height,
                            ts,
                        };
                        if hub.record_node_stats(entry).await {
                            hub.broadcast(P2pMsg::NodeStats {
                                node_id,
                                listen_addr,
                                active_workers,
                                active_miners,
                                pool_hashrate_lps,
                                height,
                                ts,
                            });
                        }
                    }
                    P2pMsg::GetCertified { known_hashes } => {
                        let items = crate::certified::load_missing_items(&known_hashes, crate::certified::MAX_CERT_BATCH_ITEMS);
                        if !items.is_empty() {
                            let _ = send_msg(&mut write_half, &P2pMsg::CertifiedBatch { items }).await;
                        }
                    }
                    P2pMsg::CertifiedBatch { items } => {
                        let batch_len = items.len();
                        let mut accepted = 0usize;
                        for item in items {
                            if crate::certified::merge_certified_item(&item) {
                                accepted += 1;
                            }
                        }
                        if accepted > 0 {
                            tracing::info!("Synced {accepted} certified discoveries from {peer_id}");
                        }
                        if batch_len >= crate::certified::MAX_CERT_BATCH_ITEMS {
                            let known_hashes = crate::certified::list_known_hashes();
                            let _ = send_msg(&mut write_half, &P2pMsg::GetCertified { known_hashes }).await;
                        }
                    }
                    P2pMsg::NewCertified { item } => {
                        if crate::certified::merge_certified_item(&item) {
                            tracing::info!("Accepted P2P certified discovery {} from {peer_id}", item.ligand_hash);
                            hub.broadcast(P2pMsg::NewCertified { item });
                        }
                    }
                }
            }
            gossip = rx.recv() => {
                if let Ok(msg) = gossip {
                    if send_msg(&mut write_half, &msg).await.is_err() {
                        break;
                    }
                }
            }
        }
    }

    hub.connected_peers.write().await.remove(&peer_id);
    Ok(())
}
