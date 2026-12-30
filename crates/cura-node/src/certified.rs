//! Autonomous certified discovery storage & P2P gossip helpers.
//!
//! Every full node stores AutoDock Vina / RDKit certified discoveries in its own
//! local certified directory (`CURA_CERT_DIR`, or `/var/lib/curahash/certified` if
//! present, otherwise `<datadir>/certified`) and gossips newly certified items to
//! peers over P2P without altering blockchain consensus.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static CERT_DIR: OnceLock<String> = OnceLock::new();
static CERT_IO_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub const MAX_CERT_SDF_BYTES: usize = 128 * 1024;
pub const MAX_CERT_BATCH_ITEMS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CertifiedItem {
    pub ligand_hash: String,
    pub entry: serde_json::Value,
    pub sdf: String,
}

fn io_lock() -> &'static Mutex<()> {
    CERT_IO_LOCK.get_or_init(|| Mutex::new(()))
}

pub fn init_certified_dir(data_dir: &Path) -> String {
    CERT_DIR
        .get_or_init(|| {
            if let Ok(env_dir) = std::env::var("CURA_CERT_DIR") {
                let d = env_dir.trim().to_string();
                if !d.is_empty() {
                    let _ = std::fs::create_dir_all(&d);
                    return d;
                }
            }
            let legacy = Path::new("/var/lib/curahash/certified");
            if legacy.join("index.json").exists() {
                return legacy.to_string_lossy().to_string();
            }
            let local = data_dir.join("certified");
            let _ = std::fs::create_dir_all(&local);
            local.to_string_lossy().to_string()
        })
        .clone()
}

pub fn certified_dir() -> String {
    CERT_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| "/var/lib/curahash/certified".to_string())
}

pub fn is_valid_ligand_hash(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn read_index_value(dir: &str) -> serde_json::Value {
    let p = PathBuf::from(dir).join("index.json");
    if let Ok(txt) = std::fs::read_to_string(&p) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
            if v.is_object() {
                return v;
            }
        }
    }
    serde_json::json!({
        "certifier_version": "p2p-sync",
        "count": 0,
        "lab_certified": 0,
        "molecules": []
    })
}

pub fn list_known_hashes() -> Vec<String> {
    let _g = io_lock().lock().unwrap_or_else(|e| e.into_inner());
    let idx = read_index_value(&certified_dir());
    let mut out = Vec::new();
    if let Some(arr) = idx.get("molecules").and_then(|v| v.as_array()) {
        for m in arr {
            if let Some(h) = m.get("ligand_hash").and_then(|v| v.as_str()) {
                if is_valid_ligand_hash(h) {
                    out.push(h.to_string());
                }
            }
        }
    }
    out
}

pub fn load_missing_items(peer_known: &[String], max_items: usize) -> Vec<CertifiedItem> {
    let _g = io_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = certified_dir();
    let idx = read_index_value(&dir);
    let known: HashSet<&str> = peer_known.iter().map(|s| s.as_str()).collect();
    let mut items = Vec::new();
    let limit = max_items.min(MAX_CERT_BATCH_ITEMS);
    if let Some(arr) = idx.get("molecules").and_then(|v| v.as_array()) {
        for m in arr {
            if items.len() >= limit {
                break;
            }
            let Some(h) = m.get("ligand_hash").and_then(|v| v.as_str()) else {
                continue;
            };
            if !is_valid_ligand_hash(h) || known.contains(h) {
                continue;
            }
            let sdf_path = PathBuf::from(&dir).join(format!("{h}.sdf"));
            let Ok(sdf) = std::fs::read_to_string(&sdf_path) else {
                continue;
            };
            if sdf.is_empty() || sdf.len() > MAX_CERT_SDF_BYTES {
                continue;
            }
            items.push(CertifiedItem {
                ligand_hash: h.to_string(),
                entry: m.clone(),
                sdf,
            });
        }
    }
    items
}

pub fn load_items_by_hashes(hashes: &[String]) -> Vec<CertifiedItem> {
    let _g = io_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = certified_dir();
    let idx = read_index_value(&dir);
    let wanted: HashSet<&str> = hashes.iter().map(|s| s.as_str()).collect();
    let mut items = Vec::new();
    if let Some(arr) = idx.get("molecules").and_then(|v| v.as_array()) {
        for m in arr {
            let Some(h) = m.get("ligand_hash").and_then(|v| v.as_str()) else {
                continue;
            };
            if !wanted.contains(h) || !is_valid_ligand_hash(h) {
                continue;
            }
            let sdf_path = PathBuf::from(&dir).join(format!("{h}.sdf"));
            if let Ok(sdf) = std::fs::read_to_string(&sdf_path) {
                if !sdf.is_empty() && sdf.len() <= MAX_CERT_SDF_BYTES {
                    items.push(CertifiedItem {
                        ligand_hash: h.to_string(),
                        entry: m.clone(),
                        sdf,
                    });
                }
            }
        }
    }
    items
}

/// Validate and merge a P2P-received certified discovery into local storage.
/// Returns `true` if the item was newly added (should be re-gossiped).
pub fn merge_certified_item(item: &CertifiedItem) -> bool {
    if !is_valid_ligand_hash(&item.ligand_hash) {
        return false;
    }
    if item.sdf.is_empty() || item.sdf.len() > MAX_CERT_SDF_BYTES {
        return false;
    }
    let Some(obj) = item.entry.as_object() else {
        return false;
    };
    if obj.get("ligand_hash").and_then(|v| v.as_str()) != Some(item.ligand_hash.as_str()) {
        return false;
    }
    let Some(vina) = obj.get("vina_kcal").and_then(|v| v.as_f64()) else {
        return false;
    };
    if !vina.is_finite() || !(-30.0..=10.0).contains(&vina) {
        return false;
    }

    let _g = io_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = certified_dir();
    let _ = std::fs::create_dir_all(&dir);
    let mut idx = read_index_value(&dir);

    let already = idx
        .get("molecules")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .any(|m| m.get("ligand_hash").and_then(|v| v.as_str()) == Some(item.ligand_hash.as_str()))
        })
        .unwrap_or(false);
    if already {
        return false;
    }

    let sdf_path = PathBuf::from(&dir).join(format!("{}.sdf", item.ligand_hash));
    if std::fs::write(&sdf_path, &item.sdf).is_err() {
        return false;
    }

    let Some(map) = idx.as_object_mut() else {
        return false;
    };
    let arr = map
        .entry("molecules")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut();
    let Some(mols) = arr else {
        return false;
    };
    mols.push(item.entry.clone());
    let total = mols.len();
    let lab_cert = mols
        .iter()
        .filter(|m| m.get("lab_certified").and_then(|v| v.as_bool()).unwrap_or(false))
        .count();
    map.insert("count".to_string(), serde_json::json!(total));
    map.insert("lab_certified".to_string(), serde_json::json!(lab_cert));

    let tmp_path = PathBuf::from(&dir).join("index.json.tmp");
    let final_path = PathBuf::from(&dir).join("index.json");
    if let Ok(serialized) = serde_json::to_string(&idx) {
        if std::fs::write(&tmp_path, serialized).is_ok() {
            let _ = std::fs::rename(&tmp_path, &final_path);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_hash_check() {
        assert!(is_valid_ligand_hash(&"a".repeat(64)));
        assert!(!is_valid_ligand_hash("short"));
        assert!(!is_valid_ligand_hash(&"A".repeat(64)));
    }
}
