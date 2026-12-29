//! MolHash-V1 (v0.3.0): 100% deterministic fixed-point (i32/i64) molecular ligand-receptor
//! docking engine using real RCSB PDB X-ray binding pockets (1VQQ, 4TZK, 3QGT) and
//! chemically valid combinatorial antibiotic SMILES molecules.

pub mod pdb_pockets;
pub mod pdb_pockets_v3;
pub mod pdb_pockets_onco_neuro;
pub mod smiles_lib;
pub mod smiles_lib_v3;

/// Block height at which MolHash-V3 (256x128 chemical space + 10/10 validated HOLO PDB targets)
/// activates automatically on the main Testnet (~22:00 CET, Dec 28 2026). All V2 balances preserved.
pub const V3_ACTIVATION_HEIGHT: u64 = 1360;
pub const SEASON_ROTATION_HEIGHT: u64 = 2120;
pub const SEASON_PERIOD_BLOCKS: u64 = 360;

use serde::{Deserialize, Serialize};

use crate::pdb_pockets::{
    pdb_atoms,
    POCKET_1VQQ, POCKET_1VQQ_SHA256,
    POCKET_4TZK, POCKET_4TZK_SHA256,
    POCKET_3QGT, POCKET_3QGT_SHA256,
    POCKET_3UE3, POCKET_3UE3_SHA256,
    POCKET_3UHM, POCKET_3UHM_SHA256,
    POCKET_5E1L, POCKET_5E1L_SHA256,
    POCKET_4K4O, POCKET_4K4O_SHA256,
    POCKET_6LU7, POCKET_6LU7_SHA256,
    POCKET_2FOM, POCKET_2FOM_SHA256,
    POCKET_3IUT, POCKET_3IUT_SHA256,
};
use crate::smiles_lib::{assemble_ligand_3d, build_smiles, RGROUPS, SCAFFOLDS};

pub const COORD_SCALE: i32 = 1000;
pub const ENERGY_SCALE: i32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum AtomType {
    Carbon = 0,
    NitrogenDonor = 1,
    OxygenAcceptor = 2,
    Hydroxyl = 3,
    Halogen = 4,
    Sulfur = 5,
    PosCharge = 6,
    NegCharge = 7,
}

impl AtomType {
    pub fn from_u8(v: u8) -> Self {
        match v & 7 {
            0 => Self::Carbon,
            1 => Self::NitrogenDonor,
            2 => Self::OxygenAcceptor,
            3 => Self::Hydroxyl,
            4 => Self::Halogen,
            5 => Self::Sulfur,
            6 => Self::PosCharge,
            _ => Self::NegCharge,
        }
    }

    pub fn vdw_radius_ma(self) -> i32 {
        match self {
            Self::Carbon => 1700,
            Self::NitrogenDonor | Self::PosCharge => 1550,
            Self::OxygenAcceptor | Self::Hydroxyl | Self::NegCharge => 1520,
            Self::Halogen => 1470,
            Self::Sulfur => 1800,
        }
    }

    pub fn is_hydrophobic(self) -> bool {
        matches!(self, Self::Carbon | Self::Halogen | Self::Sulfur)
    }

    pub fn is_hbond_donor(self) -> bool {
        matches!(self, Self::NitrogenDonor | Self::Hydroxyl | Self::PosCharge)
    }

    pub fn is_hbond_acceptor(self) -> bool {
        matches!(self, Self::OxygenAcceptor | Self::Hydroxyl | Self::NegCharge)
    }

    pub fn charge(self) -> i32 {
        match self {
            Self::PosCharge => 1,
            Self::NegCharge => -1,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Atom3D {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub kind: AtomType,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProteinTarget {
    pub target_id: String,
    pub name: String,
    pub disease: String,
    pub pdb_reference: String,
    pub pocket_seed: [u8; 32],
    pub min_affinity_mkcal: i32,
    pub pocket_atoms: Vec<Atom3D>,
}

/// Compact verifiable summary of a screened real SMILES molecular candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MolecularCandidate {
    pub target_id: String,
    pub nonce: u64,
    pub heavy_atoms: u8,
    pub molecular_weight_da: u32,
    pub hbond_donors: u8,
    pub hbond_acceptors: u8,
    pub rotatable_bonds: u8,
    pub lipinski_pass: bool,
    /// Binding affinity in milli-kcal/mol (e.g. -8420 = -8.420 kcal/mol).
    pub affinity_mkcal: i32,
    /// Real chemically valid SMILES string (and medicinal scaffold tag).
    pub formula: String,
    pub ligand_hash: [u8; 32],
    pub proof_hash: [u8; 32],
}

pub fn expand_pocket_atoms(pocket_seed: &[u8; 32], count: usize) -> Vec<Atom3D> {
    let mut atoms = Vec::with_capacity(count);
    let mut xof = blake3::Hasher::new();
    xof.update(b"CURAHASH_POCKET_V1");
    xof.update(pocket_seed);
    let mut reader = xof.finalize_xof();

    for i in 0..count {
        let mut buf = [0u8; 16];
        reader.fill(&mut buf);
        let raw_x = i32::from_le_bytes(buf[0..4].try_into().unwrap());
        let raw_y = i32::from_le_bytes(buf[4..8].try_into().unwrap());
        let raw_z = i32::from_le_bytes(buf[8..12].try_into().unwrap());
        let mut x = (raw_x.rem_euclid(16000)) - 8000;
        let mut y = (raw_y.rem_euclid(16000)) - 8000;
        let mut z = (raw_z.rem_euclid(16000)) - 8000;
        let r2 = (x as i64) * (x as i64) + (y as i64) * (y as i64) + (z as i64) * (z as i64);
        if r2 < 3500i64 * 3500i64 {
            let push = 4200 + ((i as i32) % 4) * 700;
            if x.abs() >= y.abs() && x.abs() >= z.abs() {
                x = if x >= 0 { push } else { -push };
            } else if y.abs() >= z.abs() {
                y = if y >= 0 { push } else { -push };
            } else {
                z = if z >= 0 { push } else { -push };
            }
        }
        let kind = match buf[12] % 16 {
            0..=5 => AtomType::Carbon,
            6..=8 => AtomType::NitrogenDonor,
            9..=11 => AtomType::OxygenAcceptor,
            12 => AtomType::Hydroxyl,
            13 => AtomType::Sulfur,
            14 => AtomType::PosCharge,
            _ => AtomType::NegCharge,
        };
        atoms.push(Atom3D { x, y, z, kind });
    }
    atoms
}

/// Returns the 3 genesis scientific targets using REAL experimental RCSB PDB X-ray crystal pockets!
pub fn genesis_targets() -> Vec<ProteinTarget> {
    let defs: &[(&str, &str, &str, &str, &str, &[(i32, i32, i32, u8); 64])] = &[
        ("TARGET-001", "MRSA PBP2a Active Site (Ser403)", "Methicillin-resistant Staphylococcus aureus", "1VQQ", POCKET_1VQQ_SHA256, &POCKET_1VQQ),
        ("TARGET-002", "M. tuberculosis InhA Reductase", "Multidrug-Resistant Tuberculosis (MDR-TB)", "4TZK", POCKET_4TZK_SHA256, &POCKET_4TZK),
        ("TARGET-003", "P. falciparum PfDHFR-TS", "Drug-Resistant Malaria", "3QGT", POCKET_3QGT_SHA256, &POCKET_3QGT),
        ("TARGET-004", "A. baumannii PBP3 Transpeptidase", "Carbapenem-Resistant Acinetobacter baumannii", "3UE3", POCKET_3UE3_SHA256, &POCKET_3UE3),
        ("TARGET-005", "P. aeruginosa LpxC Deacetylase", "Multidrug-Resistant Pseudomonas aeruginosa", "3UHM", POCKET_3UHM_SHA256, &POCKET_3UHM),
        ("TARGET-006", "K. pneumoniae KPC-2 Carbapenemase", "Carbapenem-Resistant Klebsiella pneumoniae", "5E1L", POCKET_5E1L_SHA256, &POCKET_5E1L),
        ("TARGET-007", "E. coli DNA Gyrase B ATPase", "ESBL / Carbapenem-Resistant E. coli", "4K4O", POCKET_4K4O_SHA256, &POCKET_4K4O),
        ("TARGET-008", "SARS-CoV-2 Main Protease (Mpro)", "Coronavirus Pandemic Preparedness", "6LU7", POCKET_6LU7_SHA256, &POCKET_6LU7),
        ("TARGET-009", "Dengue Virus NS2B-NS3 Protease", "Dengue Hemorrhagic Fever", "2FOM", POCKET_2FOM_SHA256, &POCKET_2FOM),
        ("TARGET-010", "T. cruzi Cruzain Cysteine Protease", "Chagas Disease", "3IUT", POCKET_3IUT_SHA256, &POCKET_3IUT),
    ];
    defs.iter().map(|&(tid, name, disease, pdb, sha, raw)| ProteinTarget {
        target_id: tid.into(),
        name: name.into(),
        disease: disease.into(),
        pdb_reference: format!("PDB:{pdb} ({})", &sha[..8]),
        pocket_seed: *blake3::hash(sha.as_bytes()).as_bytes(),
        min_affinity_mkcal: -4500,
        pocket_atoms: pdb_atoms(raw),
    }).collect()
}

pub fn build_target(
    target_id: String,
    name: String,
    disease: String,
    pdb_reference: String,
    pocket_seed: [u8; 32],
    min_affinity_mkcal: i32,
) -> ProteinTarget {
    let pocket_atoms = expand_pocket_atoms(&pocket_seed, 64);
    ProteinTarget {
        target_id,
        name,
        disease,
        pdb_reference,
        pocket_seed,
        min_affinity_mkcal,
        pocket_atoms,
    }
}

#[inline]
pub fn isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = 1u64 << ((64 - n.leading_zeros()).div_ceil(2));
    loop {
        let y = (x + n / x) >> 1;
        if y >= x {
            return x;
        }
        x = y;
    }
}

#[inline]
fn exp_neg_fixed(u: i64) -> i64 {
    if u <= 0 {
        return 1000;
    }
    if u >= 6000 {
        return 0;
    }
    let denom = 1000i64 + u + (u * u) / 2000;
    1_000_000i64 / denom.max(1)
}

pub fn score_ligand_affinity(pocket: &[Atom3D], ligand: &[Atom3D], rot_bonds: u8) -> i32 {
    let mut raw_energy: i64 = 0;
    for la in ligand {
        let lr = la.kind.vdw_radius_ma();
        for pa in pocket {
            let dx = (la.x - pa.x) as i64;
            let dy = (la.y - pa.y) as i64;
            let dz = (la.z - pa.z) as i64;
            let d2 = (dx * dx + dy * dy + dz * dz) as u64;
            if d2 > 64_000_000 {
                continue;
            }
            let dist = isqrt_u64(d2) as i64;
            let opt = (lr + pa.kind.vdw_radius_ma()) as i64;
            let d = dist - opt;

            let g1_arg = (d * d) / 250;
            raw_energy -= (36 * exp_neg_fixed(g1_arg)) / 1000;

            let dm3 = d - 3000;
            let g2_arg = (dm3 * dm3) / 4000;
            raw_energy -= (5 * exp_neg_fixed(g2_arg)) / 1000;

            if d < 0 {
                raw_energy += (840 * d * d) / 1_000_000;
            }
            if la.kind.is_hydrophobic() && pa.kind.is_hydrophobic() && d < 1500 {
                let ramp = if d <= 500 { 1000 } else { 1500 - d };
                raw_energy -= (35 * ramp) / 1000;
            }
            let hbond = (la.kind.is_hbond_donor() && pa.kind.is_hbond_acceptor())
                || (la.kind.is_hbond_acceptor() && pa.kind.is_hbond_donor());
            if hbond && d < 200 {
                let ramp = if d <= -700 {
                    1000
                } else {
                    ((200 - d) * 1000) / 900
                };
                raw_energy -= (587 * ramp) / 1000;
            }
            let q = (la.kind.charge() * pa.kind.charge()) as i64;
            if q != 0 {
                let denom = (dist.max(2000)) / 100;
                raw_energy += (q * 4500) / denom;
            }
        }
    }
    let entropy_denom = 1000i64 + (rot_bonds as i64) * 58;
    let final_mkcal = (raw_energy * 2500) / entropy_denom;
    final_mkcal.clamp(-25_000, 50_000) as i32
}

/// Deterministic MolHash-V1 (v0.3.0) evaluation: selects a real chemically valid SMILES
/// antibiotic scaffold + (R1, R2, R3) substituents + rigid 3D pose inside the real PDB pocket.
pub fn evaluate_candidate(
    header_prefix: &[u8],
    target: &ProteinTarget,
    nonce: u64,
) -> MolecularCandidate {
    let mut h = blake3::Hasher::new();
    h.update(b"CURAHASH_DOCK_V2");
    h.update(header_prefix);
    h.update(target.target_id.as_bytes());
    h.update(&nonce.to_le_bytes());
    let seed = *h.finalize().as_bytes();

    // MolHash-V2: 64 medicinal/natural scaffolds x 64^4 Enamine-style R-groups = 1,073,741,824 SMILES molecules
    let scaf_idx = (seed[0] & 63) as usize;
    let r1 = (seed[1] & 63) as usize;
    let r2 = (seed[2] & 63) as usize;
    let r3 = (seed[3] & 63) as usize;
    let r4 = (seed[10] & 63) as usize;

    // Select rigid 3D pose (Euler rotation indices 0..16 + translation -2.5 A .. +2.5 A inside PDB cleft)
    let ax = (seed[4] & 15) as usize;
    let ay = (seed[5] & 15) as usize;
    let az = (seed[6] & 15) as usize;
    let tx = ((seed[7] as i32) * 20) - 2550;
    let ty = ((seed[8] as i32) * 20) - 2550;
    let tz = ((seed[9] as i32) * 20) - 2550;

    let raw_atoms = assemble_ligand_3d(scaf_idx, r1, r2, r3, r4, ax, ay, az, tx, ty, tz);
    let atoms: Vec<Atom3D> = raw_atoms
        .iter()
        .map(|&(x, y, z, kind)| Atom3D { x, y, z, kind })
        .collect();

    let sc = &SCAFFOLDS[scaf_idx];
    let rot_bonds = sc.base_rot + RGROUPS[r1].rot + RGROUPS[r2].rot + RGROUPS[r3].rot + RGROUPS[r4].rot;
    let mw = sc.base_mw_da + RGROUPS[r1].mw_da + RGROUPS[r2].mw_da + RGROUPS[r3].mw_da + RGROUPS[r4].mw_da;
    let hbd = sc.base_hbd + RGROUPS[r1].hbd + RGROUPS[r2].hbd + RGROUPS[r3].hbd + RGROUPS[r4].hbd;
    let hba = sc.base_hba + RGROUPS[r1].hba + RGROUPS[r2].hba + RGROUPS[r3].hba + RGROUPS[r4].hba;
    let lipinski_pass = mw <= 500 && hbd <= 5 && hba <= 10;

    let affinity_mkcal = score_ligand_affinity(&target.pocket_atoms, &atoms, rot_bonds);

    // Compact deterministic ligand commitment (scaffold + 4 R-groups + 3D pose)
    let mut lh = blake3::Hasher::new();
    lh.update(b"CURAHASH_SMILES_POSE_V3");
    lh.update(&[scaf_idx as u8, r1 as u8, r2 as u8, r3 as u8, r4 as u8, ax as u8, ay as u8, az as u8]);
    lh.update(&tx.to_le_bytes());
    lh.update(&ty.to_le_bytes());
    lh.update(&tz.to_le_bytes());
    let ligand_hash = *lh.finalize().as_bytes();

    let mut ph = blake3::Hasher::new();
    ph.update(b"CURAHASH_PROOF_V1");
    ph.update(header_prefix);
    ph.update(target.target_id.as_bytes());
    ph.update(&nonce.to_le_bytes());
    ph.update(&ligand_hash);
    ph.update(&affinity_mkcal.to_le_bytes());
    let proof_hash = *ph.finalize().as_bytes();

    let smiles = build_smiles(scaf_idx, r1, r2, r3, r4);
    let formula = format!("{} | {}", sc.name, smiles);

    MolecularCandidate {
        target_id: target.target_id.clone(),
        nonce,
        heavy_atoms: 20,
        molecular_weight_da: mw,
        hbond_donors: hbd,
        hbond_acceptors: hba,
        rotatable_bonds: rot_bonds,
        lipinski_pass,
        affinity_mkcal,
        formula,
        ligand_hash,
        proof_hash,
    }
}

#[inline]
pub fn hash_meets_target(hash: &[u8; 32], target: &[u8; 32]) -> bool {
    for i in 0..32 {
        if hash[i] < target[i] {
            return true;
        }
        if hash[i] > target[i] {
            return false;
        }
    }
    true
}

pub fn difficulty_to_target(difficulty: u64) -> [u8; 32] {
    let diff = difficulty.max(1) as u128;
    let top = u128::MAX / diff;
    let mut out = [0xFFu8; 32];
    out[0..16].copy_from_slice(&top.to_be_bytes());
    out
}


/// Returns the 10 validated HOLO non-covalent RCSB PDB targets activated at `V3_ACTIVATION_HEIGHT`.
pub fn v3_holo_targets() -> Vec<ProteinTarget> {
    use crate::pdb_pockets_v3::{
        pdb_atoms as pdb_atoms_v3,
        POCKET_7UT5, POCKET_7UT5_SHA256,
        POCKET_4TZK, POCKET_4TZK_SHA256,
        POCKET_3QGT, POCKET_3QGT_SHA256,
        POCKET_3G7E, POCKET_3G7E_SHA256,
        POCKET_3UHM, POCKET_3UHM_SHA256,
        POCKET_4CUZ, POCKET_4CUZ_SHA256,
        POCKET_4K4O, POCKET_4K4O_SHA256,
        POCKET_7RM2, POCKET_7RM2_SHA256,
        POCKET_4QXM, POCKET_4QXM_SHA256,
        POCKET_5MMN, POCKET_5MMN_SHA256,
    };
    let defs: &[(&str, &str, &str, &str, &str, &[(i32, i32, i32, u8); 64])] = &[
        ("TARGET-001", "A. baumannii DHODH (Holo OBR)", "Carbapenem-Resistant Acinetobacter baumannii (ESKAPE)", "7UT5", POCKET_7UT5_SHA256, &POCKET_7UT5),
        ("TARGET-002", "M. tuberculosis InhA Reductase (Holo 641)", "Multidrug-Resistant Tuberculosis (MDR-TB)", "4TZK", POCKET_4TZK_SHA256, &POCKET_4TZK),
        ("TARGET-003", "P. falciparum PfDHFR-TS (Holo CP6)", "Drug-Resistant Malaria", "3QGT", POCKET_3QGT_SHA256, &POCKET_3QGT),
        ("TARGET-004", "S. aureus MRSA Gyrase B (Holo B46)", "Methicillin-Resistant Staphylococcus aureus (ESKAPE)", "3G7E", POCKET_3G7E_SHA256, &POCKET_3G7E),
        ("TARGET-005", "P. aeruginosa LpxC Deacetylase (Holo RFN)", "Multidrug-Resistant Pseudomonas aeruginosa (ESKAPE)", "3UHM", POCKET_3UHM_SHA256, &POCKET_3UHM),
        ("TARGET-006", "S. aureus MRSA FabI Reductase (Holo AEW)", "Methicillin-Resistant Staphylococcus aureus (ESKAPE)", "4CUZ", POCKET_4CUZ_SHA256, &POCKET_4CUZ),
        ("TARGET-007", "E. coli DNA Gyrase B ATPase (Holo DOO)", "ESBL / Carbapenem-Resistant E. coli (ESKAPE)", "4K4O", POCKET_4K4O_SHA256, &POCKET_4K4O),
        ("TARGET-008", "SARS-CoV-2 Mpro Non-Covalent (Holo 5YJ)", "Coronavirus Pandemic Preparedness", "7RM2", POCKET_7RM2_SHA256, &POCKET_7RM2),
        ("TARGET-009", "M. tuberculosis InhA Non-Covalent (Holo 713)", "Multidrug-Resistant Tuberculosis (MDR-TB)", "4QXM", POCKET_4QXM_SHA256, &POCKET_4QXM),
        ("TARGET-010", "E. coli DNA Gyrase B (Holo O54)", "ESBL / Carbapenem-Resistant E. coli (ESKAPE)", "5MMN", POCKET_5MMN_SHA256, &POCKET_5MMN),
    ];
    defs.iter().map(|&(tid, name, disease, pdb, sha, raw)| ProteinTarget {
        target_id: tid.into(),
        name: name.into(),
        disease: disease.into(),
        pdb_reference: format!("PDB:{} (sha256:{}..)", pdb, &sha[..12]),
        pocket_seed: *blake3::hash(format!("CURAHASH_PDB_{}_{}", pdb, sha).as_bytes()).as_bytes(),
        min_affinity_mkcal: -4_500,
        pocket_atoms: pdb_atoms_v3(raw),
    }).collect()
}


/// Returns the 10 validated HOLO targets for Oncology & Neurodegeneration (Cancer, Alzheimer, Parkinson).
pub fn onco_neuro_holo_targets() -> Vec<ProteinTarget> {
    use crate::pdb_pockets_onco_neuro::{
        pdb_atoms_onco_neuro,
        POCKET_3OG7, POCKET_3OG7_SHA256,
        POCKET_2HYY, POCKET_2HYY_SHA256,
        POCKET_3ERT, POCKET_3ERT_SHA256,
        POCKET_5DS3, POCKET_5DS3_SHA256,
        POCKET_4EY7, POCKET_4EY7_SHA256,
        POCKET_4EY6, POCKET_4EY6_SHA256,
        POCKET_2ZJM, POCKET_2ZJM_SHA256,
        POCKET_4A79, POCKET_4A79_SHA256,
        POCKET_3PBL, POCKET_3PBL_SHA256,
        POCKET_2V5Z, POCKET_2V5Z_SHA256,
    };
    let defs: &[(&str, &str, &str, &str, &str, &[(i32, i32, i32, u8); 64])] = &[
        ("ONCO-001", "BRAF V600E Kinase (Holo Vemurafenib)",          "Cancer — Melanoma (Oncology)",               "3OG7", POCKET_3OG7_SHA256, &POCKET_3OG7),
        ("ONCO-002", "BCR-ABL1 Tyrosine Kinase (Holo Imatinib)",      "Cancer — Leukemia (Oncology)",               "2HYY", POCKET_2HYY_SHA256, &POCKET_2HYY),
        ("ONCO-003", "Estrogen Receptor Alpha (Holo Tamoxifen)",      "Cancer — Breast Cancer (Oncology)",          "3ERT", POCKET_3ERT_SHA256, &POCKET_3ERT),
        ("ONCO-004", "PARP1 Catalytic Domain (Holo Olaparib)",        "Cancer — Breast & Ovarian (Oncology)",       "5DS3", POCKET_5DS3_SHA256, &POCKET_5DS3),
        ("ALZ-001",  "Human AChE Acetylcholinesterase (Holo E20)",    "Alzheimer's Disease (Cholinergic)",          "4EY7", POCKET_4EY7_SHA256, &POCKET_4EY7),
        ("ALZ-002",  "Human AChE Acetylcholinesterase (Holo GNT)",    "Alzheimer's Disease (Cholinergic)",          "4EY6", POCKET_4EY6_SHA256, &POCKET_4EY6),
        ("ALZ-003",  "Human BACE1 Beta-Secretase (Holo F1M)",         "Alzheimer's Disease (Amyloid Pathway)",      "2ZJM", POCKET_2ZJM_SHA256, &POCKET_2ZJM),
        ("PARK-001", "Human MAO-B Monoamine Oxidase B (Holo P1B)",    "Parkinson's Disease (Dopaminergic)",         "4A79", POCKET_4A79_SHA256, &POCKET_4A79),
        ("PARK-002", "Human Dopamine D3 Receptor (Holo Eticlopride)", "Parkinson's Disease (Dopamine Signaling)",   "3PBL", POCKET_3PBL_SHA256, &POCKET_3PBL),
        ("PARK-003", "Human MAO-B Monoamine Oxidase B (Holo SAG)",    "Parkinson's Disease (Dopaminergic)",         "2V5Z", POCKET_2V5Z_SHA256, &POCKET_2V5Z),
    ];
    defs.iter().map(|&(tid, name, disease, pdb, sha, raw)| ProteinTarget {
        target_id: tid.into(),
        name: name.into(),
        disease: disease.into(),
        pdb_reference: format!("PDB:{} (sha256:{}..)", pdb, &sha[..12]),
        pocket_seed: *blake3::hash(format!("CURAHASH_PDB_{}_{}", pdb, sha).as_bytes()).as_bytes(),
        min_affinity_mkcal: -4_500,
        pocket_atoms: pdb_atoms_onco_neuro(raw),
    }).collect()
}

/// All 20 validated HOLO targets (Antimicrobial/ESKAPE + Cancer + Alzheimer + Parkinson).
pub fn all_holo_targets() -> Vec<ProteinTarget> {
    let mut all = v3_holo_targets();
    all.extend(onco_neuro_holo_targets());
    all
}

/// Deterministic scientific season metadata for a given block height.
/// Returns (code, display_name, next_display_name, blocks_remaining, phase_index).
pub fn season_info_for_height(height: u64) -> (&'static str, &'static str, &'static str, u64, u64) {
    if height < SEASON_ROTATION_HEIGHT {
        return (
            "AMR",
            "Antibiorésistance & Pathogènes (OMS)",
            "Cancer (Oncologie)",
            SEASON_ROTATION_HEIGHT.saturating_sub(height),
            3,
        );
    }
    let elapsed = height - SEASON_ROTATION_HEIGHT;
    let phase = (elapsed / SEASON_PERIOD_BLOCKS) % 4;
    let rem = SEASON_PERIOD_BLOCKS - (elapsed % SEASON_PERIOD_BLOCKS);
    match phase {
        0 => ("CANCER",    "Cancer (Oncologie)",                  "Maladie d'Alzheimer",                  rem, 0),
        1 => ("ALZHEIMER", "Maladie d'Alzheimer",                 "Maladie de Parkinson",                 rem, 1),
        2 => ("PARKINSON", "Maladie de Parkinson",                "Antibiorésistance & Pathogènes (OMS)", rem, 2),
        _ => ("AMR",       "Antibiorésistance & Pathogènes (OMS)","Cancer (Oncologie)",                   rem, 3),
    }
}

/// Deterministic active target pool for the current scientific season at `height`.
pub fn season_targets_for_height(height: u64) -> Vec<ProteinTarget> {
    if height < SEASON_ROTATION_HEIGHT {
        return v3_holo_targets();
    }
    let phase = ((height - SEASON_ROTATION_HEIGHT) / SEASON_PERIOD_BLOCKS) % 4;
    match phase {
        0 => onco_neuro_holo_targets().into_iter().filter(|t| t.target_id.starts_with("ONCO-")).collect(),
        1 => onco_neuro_holo_targets().into_iter().filter(|t| t.target_id.starts_with("ALZ-")).collect(),
        2 => onco_neuro_holo_targets().into_iter().filter(|t| t.target_id.starts_with("PARK-")).collect(),
        _ => v3_holo_targets(),
    }
}

/// Deterministic MolHash-V3 PoUW evaluation (exact V3 consensus copy).
pub fn evaluate_candidate_v3(
    header_prefix: &[u8],
    target: &ProteinTarget,
    nonce: u64,
) -> MolecularCandidate {
    use crate::smiles_lib_v3::{assemble_ligand_3d_v3 as assemble_ligand_3d, build_smiles_v3 as build_smiles, RGROUPS_V3 as RGROUPS, SCAFFOLDS_V3 as SCAFFOLDS};
    let mut h = blake3::Hasher::new();
    h.update(b"CURAHASH_DOCK_V3");
    h.update(header_prefix);
    h.update(target.target_id.as_bytes());
    h.update(&nonce.to_le_bytes());
    let seed = *h.finalize().as_bytes();

    // MolHash-V2: 64 medicinal/natural scaffolds x 64^4 Enamine-style R-groups = 1,073,741,824 SMILES molecules
    let scaf_idx = seed[0] as usize;
    let r1 = (seed[1] & 127) as usize;
    let r2 = (seed[2] & 127) as usize;
    let r3 = (seed[3] & 127) as usize;
    let r4 = (seed[10] & 127) as usize;

    // Select rigid 3D pose (Euler rotation indices 0..16 + translation -2.5 A .. +2.5 A inside PDB cleft)
    let ax = (seed[4] & 15) as usize;
    let ay = (seed[5] & 15) as usize;
    let az = (seed[6] & 15) as usize;
    let tx = ((seed[7] as i32) * 20) - 2550;
    let ty = ((seed[8] as i32) * 20) - 2550;
    let tz = ((seed[9] as i32) * 20) - 2550;

    let raw_atoms = assemble_ligand_3d(scaf_idx, r1, r2, r3, r4, ax, ay, az, tx, ty, tz);
    let atoms: Vec<Atom3D> = raw_atoms
        .iter()
        .map(|&(x, y, z, kind)| Atom3D { x, y, z, kind })
        .collect();

    let sc = &SCAFFOLDS[scaf_idx];
    let rot_bonds = sc.base_rot + RGROUPS[r1].rot + RGROUPS[r2].rot + RGROUPS[r3].rot + RGROUPS[r4].rot;
    let mw = sc.base_mw_da + RGROUPS[r1].mw_da + RGROUPS[r2].mw_da + RGROUPS[r3].mw_da + RGROUPS[r4].mw_da;
    let hbd = sc.base_hbd + RGROUPS[r1].hbd + RGROUPS[r2].hbd + RGROUPS[r3].hbd + RGROUPS[r4].hbd;
    let hba = sc.base_hba + RGROUPS[r1].hba + RGROUPS[r2].hba + RGROUPS[r3].hba + RGROUPS[r4].hba;
    let lipinski_pass = mw <= 500 && hbd <= 5 && hba <= 10;

    let affinity_mkcal = score_ligand_affinity(&target.pocket_atoms, &atoms, rot_bonds);

    // Compact deterministic ligand commitment (scaffold + 4 R-groups + 3D pose)
    let mut lh = blake3::Hasher::new();
    lh.update(b"CURAHASH_SMILES_POSE_V3");
    lh.update(&[scaf_idx as u8, r1 as u8, r2 as u8, r3 as u8, r4 as u8, ax as u8, ay as u8, az as u8]);
    lh.update(&tx.to_le_bytes());
    lh.update(&ty.to_le_bytes());
    lh.update(&tz.to_le_bytes());
    let ligand_hash = *lh.finalize().as_bytes();

    let mut ph = blake3::Hasher::new();
    ph.update(b"CURAHASH_PROOF_V1");
    ph.update(header_prefix);
    ph.update(target.target_id.as_bytes());
    ph.update(&nonce.to_le_bytes());
    ph.update(&ligand_hash);
    ph.update(&affinity_mkcal.to_le_bytes());
    let proof_hash = *ph.finalize().as_bytes();

    let smiles = build_smiles(scaf_idx, r1, r2, r3, r4);
    let formula = format!("{} | {}", sc.name, smiles);

    MolecularCandidate {
        target_id: target.target_id.clone(),
        nonce,
        heavy_atoms: 20,
        molecular_weight_da: mw,
        hbond_donors: hbd,
        hbond_acceptors: hba,
        rotatable_bonds: rot_bonds,
        lipinski_pass,
        affinity_mkcal,
        formula,
        ligand_hash,
        proof_hash,
    }
}

#[inline]
/// Height-aware PoUW evaluation: MolHash-V2 for height < V3_ACTIVATION_HEIGHT, MolHash-V3 for height >= V3_ACTIVATION_HEIGHT.
pub fn evaluate_candidate_at_height(
    header_prefix: &[u8],
    target: &ProteinTarget,
    nonce: u64,
    height: u64,
) -> MolecularCandidate {
    if height >= V3_ACTIVATION_HEIGHT {
        evaluate_candidate_v3(header_prefix, target, nonce)
    } else {
        evaluate_candidate(header_prefix, target, nonce)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn deterministic_real_pdb_smiles_evaluation() {
        let targets = genesis_targets();
        let target = &targets[0];
        let prefix = b"curahash_v03_pdb_test";

        let t0 = Instant::now();
        let c1 = evaluate_candidate(prefix, target, 123);
        let dt = t0.elapsed();
        let c2 = evaluate_candidate(prefix, target, 123);

        assert_eq!(c1, c2);
        assert!(dt.as_millis() < 50);
        assert!(c1.formula.contains('|'));
    }

    #[test]
    fn difficulty_target_monotonic() {
        assert!(difficulty_to_target(10_000) < difficulty_to_target(1));
    }
}
