//! Crash-safe append-only block storage + state rebuild. Every node keeps the full chain.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use cura_core::Block;

pub struct Storage {
    pub datadir: PathBuf,
    blocks_path: PathBuf,
}

impl Storage {
    pub fn open(datadir: &Path) -> Result<Self> {
        fs::create_dir_all(datadir)?;
        let blocks_path = datadir.join("blocks.jsonl");
        if !blocks_path.exists() {
            File::create(&blocks_path)?;
        }
        Ok(Self {
            datadir: datadir.to_path_buf(),
            blocks_path,
        })
    }

    pub fn load_blocks(&self) -> Result<Vec<Block>> {
        let f = File::open(&self.blocks_path)?;
        let mut out = Vec::new();
        for line in BufReader::new(f).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Block>(&line) {
                Ok(b) => out.push(b),
                Err(e) => {
                    tracing::warn!("skipping corrupted block line: {e}");
                    break;
                }
            }
        }
        Ok(out)
    }

    pub fn append_block(&self, block: &Block) -> Result<()> {
        let mut f = OpenOptions::new().append(true).open(&self.blocks_path)?;
        writeln!(f, "{}", serde_json::to_string(block)?)?;
        f.sync_all()?;
        Ok(())
    }

    /// Atomically rewrite the full chain (used after a reorg to a heavier chain).
    pub fn rewrite_chain(&self, blocks: &[Block]) -> Result<()> {
        let tmp = self.datadir.join("blocks.jsonl.tmp");
        {
            let mut f = File::create(&tmp)?;
            for b in blocks {
                writeln!(f, "{}", serde_json::to_string(b)?)?;
            }
            f.sync_all()?;
        }
        fs::rename(&tmp, &self.blocks_path)?;
        Ok(())
    }

    pub fn load_peers(&self) -> Vec<String> {
        let p = self.datadir.join("peers.json");
        fs::read_to_string(p)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_peers(&self, peers: &[String]) {
        let p = self.datadir.join("peers.json");
        if let Ok(json) = serde_json::to_string_pretty(peers) {
            let _ = fs::write(p, json);
        }
    }
}
