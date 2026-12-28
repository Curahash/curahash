//! External Versioned SMILES Library Manifest (MolHash-V3)
//! Enables deterministic screening of curated external chemical libraries
//! (e.g. Enamine REAL, ZINC20, ChEMBL subsets) committed on-chain by SHA-256.

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryManifest {
    pub library_id: String,
    pub version: String,
    pub source: String,
    pub molecule_count: u64,
    pub sha256_hex: String,
}

impl LibraryManifest {
    pub fn verify_bytes(&self, data: &[u8]) -> bool {
        let mut h = Sha256::new();
        h.update(data);
        let got = hex::encode(h.finalize());
        got.eq_ignore_ascii_case(&self.sha256_hex)
    }

    /// Deterministically maps a block challenge + miner nonce to a library row index.
    pub fn select_index(&self, challenge_hash: &[u8; 32], nonce: u64) -> Option<u64> {
        if self.molecule_count == 0 {
            return None;
        }
        let mut h = Sha256::new();
        h.update(b"curahash-molhash-v3-lib:");
        h.update(self.library_id.as_bytes());
        h.update(challenge_hash);
        h.update(nonce.to_le_bytes());
        let out = h.finalize();
        let v = u64::from_le_bytes(out[..8].try_into().unwrap());
        Some(v % self.molecule_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smiles_lib_v3::{
        assemble_ligand_3d_v3, build_smiles_v3, CHEMICAL_SPACE_V3, RGROUPS_V3, SCAFFOLDS_V3,
    };

    #[test]
    fn v3_chemical_space_dimensions_and_determinism() {
        assert_eq!(SCAFFOLDS_V3.len(), 256);
        assert_eq!(RGROUPS_V3.len(), 128);
        assert_eq!(CHEMICAL_SPACE_V3, 68_719_476_736);

        for sc in [0usize, 63, 64, 128, 255] {
            let s1 = build_smiles_v3(sc, 0, 64, 95, 127);
            let s2 = build_smiles_v3(sc, 0, 64, 95, 127);
            assert_eq!(s1, s2);
            assert!(!s1.contains("{1}") && !s1.contains("{4}") && !s1.contains("%R"));
            let pose = assemble_ligand_3d_v3(sc, 1, 65, 96, 126, 3, 7, 11, 100, -200, 300);
            assert_eq!(pose.len(), 20);
        }
    }

    #[test]
    fn external_library_manifest_sha256_and_deterministic_selection() {
        let sample = b"CCc1nc(N)nc(N)c1-c1ccc(Cl)cc1\nO=C(O)c1ccncc1\n";
        let mut h = Sha256::new();
        h.update(sample);
        let digest = hex::encode(h.finalize());

        let m = LibraryManifest {
            library_id: "enamine-real-antibacterial-v1".into(),
            version: "1.0.0".into(),
            source: "Enamine REAL / ZINC20".into(),
            molecule_count: 10_000_000,
            sha256_hex: digest,
        };
        assert!(m.verify_bytes(sample));
        assert!(!m.verify_bytes(b"tampered"));

        let challenge = [0x42u8; 32];
        let i1 = m.select_index(&challenge, 12345).unwrap();
        let i2 = m.select_index(&challenge, 12345).unwrap();
        assert_eq!(i1, i2);
        assert!(i1 < m.molecule_count);
    }
}
