//! Autonomous certified discovery storage & P2P gossip helpers.
//!
//! Every full node stores AutoDock Vina / RDKit certified discoveries in its own
//! local certified directory (`CURA_CERT_DIR`, or `/var/lib/curahash/certified` if
//! present, otherwise `<datadir>/certified`) and gossips newly certified items to
//! peers over P2P without altering blockchain consensus.
//!
//! Every P2P-received certificate is strictly verified for:
//! - Structural SDF integrity (MDL `M  END`, `$$$$`, matching `<LIGAND_HASH>`, optional `sdf_sha256`)
//! - Strict `3.1-holo10-strict` scientific thresholds whenever `lab_certified == true`
//! - Canonical `certificate_sha256` binding all scientific metrics + SDF digest
//! - RFC 8032 Ed25519 cryptographic signature (`certifier_pubkey` + `certificate_sig`) when present

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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

pub fn is_valid_inchikey(ik: &str) -> bool {
    let b = ik.as_bytes();
    b.len() == 27
        && b[14] == b'-'
        && b[25] == b'-'
        && b[..14].iter().all(|c| c.is_ascii_uppercase())
        && b[15..25].iter().all(|c| c.is_ascii_uppercase())
        && b[26].is_ascii_uppercase()
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

/// Strictly verify structural, scientific, and cryptographic integrity of a certified discovery.
pub fn verify_certified_item(item: &CertifiedItem) -> Result<(), &'static str> {
    if !is_valid_ligand_hash(&item.ligand_hash) {
        return Err("invalid ligand_hash");
    }
    if item.sdf.is_empty() || item.sdf.len() > MAX_CERT_SDF_BYTES {
        return Err("invalid sdf size");
    }
    if !item.sdf.contains("M  END") || !item.sdf.contains("$$$$") {
        return Err("malformed sdf structure");
    }
    if !item.sdf.contains("<LIGAND_HASH>") || !item.sdf.contains(&item.ligand_hash) {
        return Err("sdf missing matching LIGAND_HASH");
    }

    let obj = item.entry.as_object().ok_or("entry not object")?;
    if obj.get("ligand_hash").and_then(|v| v.as_str()) != Some(item.ligand_hash.as_str()) {
        return Err("entry ligand_hash mismatch");
    }
    let vina = obj.get("vina_kcal").and_then(|v| v.as_f64()).ok_or("missing vina_kcal")?;
    if !vina.is_finite() || !(-30.0..=10.0).contains(&vina) {
        return Err("vina_kcal out of range");
    }

    if let Some(ik) = obj.get("inchikey").and_then(|v| v.as_str()) {
        if !is_valid_inchikey(ik) {
            return Err("invalid inchikey");
        }
    }
    if let Some(pdb_sha) = obj.get("pdb_sha256").and_then(|v| v.as_str()) {
        if !is_valid_ligand_hash(pdb_sha) {
            return Err("invalid pdb_sha256");
        }
    }

    // Strict scientific anti-forgery verification when claiming lab_certified == true
    let lab_cert = obj.get("lab_certified").and_then(|v| v.as_bool()).unwrap_or(false);
    if lab_cert {
        let req_bool = |k: &str| obj.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        if !req_bool("positive_control_passed")
            || !req_bool("lipinski")
            || !req_bool("veber")
            || !req_bool("pains_clean")
            || !req_bool("brenk_clean")
            || !req_bool("sa_pass")
            || !req_bool("beats_decoys")
        {
            return Err("lab_certified missing required scientific pass flags");
        }
        let clashes = obj.get("clashes").and_then(|v| v.as_u64()).unwrap_or(u64::MAX);
        if clashes != 0 {
            return Err("lab_certified must have 0 steric clashes");
        }
        let vinardo = obj.get("vinardo_kcal").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let vina_std = obj.get("vina_std").and_then(|v| v.as_f64()).unwrap_or(99.0);
        let enrich = obj.get("enrichment_vina_kcal").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if !vinardo.is_finite() || !vina_std.is_finite() || !enrich.is_finite() {
            return Err("non-finite scientific metric");
        }
        if vina > -7.0 || vinardo > -5.5 || vina_std > 0.5 || enrich > -0.5 {
            return Err("lab_certified fails strict 3.1-holo10-strict thresholds");
        }
        if let Some(seeds) = obj.get("vina_seeds").and_then(|v| v.as_array()) {
            if seeds.len() != 3 {
                return Err("vina_seeds must contain 3 seeds");
            }
            let mut sum = 0.0;
            for s in seeds {
                let sv = s.as_f64().ok_or("non-numeric vina_seed")?;
                if !sv.is_finite() {
                    return Err("non-finite vina_seed");
                }
                sum += sv;
            }
            if ((sum / 3.0) - vina).abs() > 0.02 {
                return Err("vina_kcal does not match mean of vina_seeds");
            }
        }
    }

    // Verify SDF SHA-256 if declared
    let actual_sdf_sha = sha256_hex(item.sdf.as_bytes());
    if let Some(decl_sdf_sha) = obj.get("sdf_sha256").and_then(|v| v.as_str()) {
        if decl_sdf_sha != actual_sdf_sha {
            return Err("sdf_sha256 mismatch");
        }
    }

    // Verify canonical certificate_sha256 if declared
    if let Some(decl_cert_sha) = obj.get("certificate_sha256").and_then(|v| v.as_str()) {
        let tid = obj.get("target_id").and_then(|v| v.as_str()).unwrap_or("");
        let pdb_sha = obj.get("pdb_sha256").and_then(|v| v.as_str()).unwrap_or("");
        let ik = obj.get("inchikey").and_then(|v| v.as_str()).unwrap_or("");
        let vina_std = obj.get("vina_std").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let vinardo = obj.get("vinardo_kcal").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let clashes = obj.get("clashes").and_then(|v| v.as_u64()).unwrap_or(0);
        let canonical = format!(
            "{}|{}|{}|{}|{:.2}|{:.2}|{:.2}|{}|{}|{}",
            item.ligand_hash,
            tid,
            pdb_sha,
            ik,
            vina,
            vina_std,
            vinardo,
            clashes,
            if lab_cert { 1 } else { 0 },
            actual_sdf_sha
        );
        let expected_cert_sha = sha256_hex(canonical.as_bytes());
        if decl_cert_sha != expected_cert_sha {
            return Err("certificate_sha256 mismatch");
        }

        // Verify RFC 8032 Ed25519 signature if pubkey & sig are present
        if let (Some(pk_hex), Some(sig_hex)) = (
            obj.get("certifier_pubkey").and_then(|v| v.as_str()),
            obj.get("certificate_sig").and_then(|v| v.as_str()),
        ) {
            let pk_bytes = hex::decode(pk_hex).map_err(|_| "invalid certifier_pubkey hex")?;
            let pk_arr: [u8; 32] = pk_bytes.try_into().map_err(|_| "invalid certifier_pubkey len")?;
            let vk = VerifyingKey::from_bytes(&pk_arr).map_err(|_| "invalid ed25519 pubkey")?;

            let sig_bytes = hex::decode(sig_hex).map_err(|_| "invalid certificate_sig hex")?;
            let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| "invalid certificate_sig len")?;
            let sig = Signature::from_bytes(&sig_arr);
            vk.verify_strict(decl_cert_sha.as_bytes(), &sig)
                .map_err(|_| "ed25519 signature verification failed")?;
        }
    }

    Ok(())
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
    if let Err(reason) = verify_certified_item(item) {
        tracing::warn!(
            "Rejected invalid P2P certified item {}: {reason}",
            item.ligand_hash
        );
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
    use ed25519_dalek::{Signer, SigningKey};

    fn make_signed_item() -> CertifiedItem {
        let lhash = "a".repeat(64);
        let pdb_sha = "b".repeat(64);
        let ik = "AAAAAAAAAAAAAA-BBBBBBBBBB-N";
        let sdf = format!(
            "mol\n  RDKit\n\n  0  0  0  0  0  0  0  0  0  0999 V2000\nM  END\n>  <LIGAND_HASH>\n{lhash}\n\n$$$$\n"
        );
        let sdf_sha = sha256_hex(sdf.as_bytes());
        let canonical = format!(
            "{lhash}|TARGET-001|{pdb_sha}|{ik}|-8.50|0.10|-7.20|0|1|{sdf_sha}"
        );
        let cert_sha = sha256_hex(canonical.as_bytes());
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let pk_hex = hex::encode(sk.verifying_key().to_bytes());
        let sig_hex = hex::encode(sk.sign(cert_sha.as_bytes()).to_bytes());

        CertifiedItem {
            ligand_hash: lhash.clone(),
            sdf,
            entry: serde_json::json!({
                "ligand_hash": lhash,
                "target_id": "TARGET-001",
                "pdb_sha256": pdb_sha,
                "inchikey": ik,
                "vina_kcal": -8.50,
                "vina_std": 0.10,
                "vina_seeds": [-8.40, -8.50, -8.60],
                "vinardo_kcal": -7.20,
                "enrichment_vina_kcal": -1.40,
                "beats_decoys": true,
                "positive_control_passed": true,
                "clashes": 0,
                "lipinski": true,
                "veber": true,
                "pains_clean": true,
                "brenk_clean": true,
                "sa_pass": true,
                "lab_certified": true,
                "sdf_sha256": sdf_sha,
                "certificate_sha256": cert_sha,
                "certifier_pubkey": pk_hex,
                "certificate_sig": sig_hex
            }),
        }
    }

    #[test]
    fn valid_signed_certificate_passes() {
        let item = make_signed_item();
        assert!(verify_certified_item(&item).is_ok());
    }

    #[test]
    fn tampered_vina_score_rejected() {
        let mut item = make_signed_item();
        item.entry["vina_kcal"] = serde_json::json!(-9.90);
        assert!(verify_certified_item(&item).is_err());
    }

    #[test]
    fn forged_lab_certified_rejected() {
        let mut item = make_signed_item();
        item.entry.as_object_mut().unwrap().remove("certificate_sha256");
        item.entry["vina_kcal"] = serde_json::json!(-4.50);
        assert!(verify_certified_item(&item).is_err());
    }

    #[test]
    fn tampered_sdf_rejected() {
        let mut item = make_signed_item();
        item.sdf.push_str("\n# tampered");
        assert!(verify_certified_item(&item).is_err());
    }
}
