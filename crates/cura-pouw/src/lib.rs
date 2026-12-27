//! MolHash-V1: 100% deterministic fixed-point (i32/i64) molecular ligand-receptor
//! affinity screening engine for CuraHash (CURA) Proof-of-Useful-Work.
//!
//! Zero floating-point arithmetic is used in consensus-critical paths so CPU and CUDA
//! GPU implementations match bit-for-bit across all architectures.

use serde::{Deserialize, Serialize};

/// Fixed-point coordinate scale: 1000 units = 1.000 Angstrom.
pub const COORD_SCALE: i32 = 1000;
/// Fixed-point energy scale: 1000 units = 1.000 kcal/mol (more negative = stronger binding).
pub const ENERGY_SCALE: i32 = 1000;

/// Atom pharmacophore type used in both protein binding pockets and generated ligands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum AtomType {
    /// Carbon (hydrophobic)
    Carbon = 0,
    /// Nitrogen H-bond donor (e.g., -NH-, -NH2)
    NitrogenDonor = 1,
    /// Oxygen H-bond acceptor (e.g., =O, -O-)
    OxygenAcceptor = 2,
    /// Hydroxyl / amphiprotic (-OH)
    Hydroxyl = 3,
    /// Halogen (F, Cl) hydrophobic/polar
    Halogen = 4,
    /// Sulfur / aromatic bridge
    Sulfur = 5,
    /// Positively charged group (e.g., -NH3+)
    PosCharge = 6,
    /// Negatively charged group (e.g., -COO-)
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

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Carbon => "C",
            Self::NitrogenDonor => "N",
            Self::OxygenAcceptor => "O",
            Self::Hydroxyl => "O",
            Self::Halogen => "F",
            Self::Sulfur => "S",
            Self::PosCharge => "N+",
            Self::NegCharge => "O-",
        }
    }

    /// Approximate atomic weight in Daltons (integer).
    pub fn mass_da(self) -> u32 {
        match self {
            Self::Carbon => 12,
            Self::NitrogenDonor | Self::PosCharge => 14,
            Self::OxygenAcceptor | Self::Hydroxyl | Self::NegCharge => 16,
            Self::Halogen => 19,
            Self::Sulfur => 32,
        }
    }

    /// Van der Waals radius in milli-Angstroms (1000 = 1.0 A).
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

    /// Formal charge in {-1, 0, +1}.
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
    pub x: i32, // milli-Angstroms
    pub y: i32,
    pub z: i32,
    pub kind: AtomType,
}

/// A deterministic protein binding pocket target for a scientific campaign.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProteinTarget {
    pub target_id: String,
    pub name: String,
    pub disease: String,
    pub pdb_reference: String,
    pub pocket_seed: [u8; 32],
    /// Minimum binding affinity required (milli-kcal/mol, more negative = stricter).
    pub min_affinity_mkcal: i32,
    pub pocket_atoms: Vec<Atom3D>,
}

/// Compact verifiable summary of a screened molecular ligand candidate.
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
    /// Canonical pseudo-SMILES / fragment formula for open-source export.
    pub formula: String,
    /// Deterministic ligand encoding hash.
    pub ligand_hash: [u8; 32],
    /// Final PoUW hash compared against block difficulty target.
    pub proof_hash: [u8; 32],
}

/// Deterministically expand a 32-byte pocket seed into 64 binding-pocket pharmacophore atoms
/// lining an ellipsoidal cleft of radius ~8-12 Angstroms around the origin.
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

        // Place pocket wall atoms on a shell around 4.5 A to 11.5 A so the central
        // cavity (r < 4.5 A) can host drug-sized ligands cleanly.
        let mut x = (raw_x.rem_euclid(22000)) - 11000;
        let mut y = (raw_y.rem_euclid(22000)) - 11000;
        let mut z = (raw_z.rem_euclid(22000)) - 11000;

        let r2 = (x as i64) * (x as i64) + (y as i64) * (y as i64) + (z as i64) * (z as i64);
        if r2 < 4500i64 * 4500i64 {
            // Push outward onto the binding wall along the dominant axis.
            let push = 5500 + ((i as i32) % 4) * 900;
            if x.abs() >= y.abs() && x.abs() >= z.abs() {
                x = if x >= 0 { push } else { -push };
            } else if y.abs() >= z.abs() {
                y = if y >= 0 { push } else { -push };
            } else {
                z = if z >= 0 { push } else { -push };
            }
        }

        // Weighted pharmacophore distribution typical of enzymatic active sites.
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

/// Returns the 3 genesis open-source scientific protein targets.
pub fn genesis_targets() -> Vec<ProteinTarget> {
    let specs = [
        (
            "TARGET-001",
            "MRSA PBP2a Active Site",
            "Methicillin-resistant Staphylococcus aureus (Antibiotic Resistance)",
            "PDB:1VQQ",
            -4000,
        ),
        (
            "TARGET-002",
            "M. tuberculosis InhA Reductase",
            "Multidrug-Resistant Tuberculosis (MDR-TB)",
            "PDB:4TZK",
            -4000,
        ),
        (
            "TARGET-003",
            "P. falciparum PfDHFR-TS",
            "Drug-Resistant Malaria",
            "PDB:3QGT",
            -4000,
        ),
    ];

    specs
        .into_iter()
        .map(|(id, name, disease, pdb, min_aff)| {
            let pocket_seed = *blake3::hash(format!("CURA_GENESIS_TARGET:{id}:{pdb}").as_bytes()).as_bytes();
            let pocket_atoms = expand_pocket_atoms(&pocket_seed, 64);
            ProteinTarget {
                target_id: id.to_string(),
                name: name.to_string(),
                disease: disease.to_string(),
                pdb_reference: pdb.to_string(),
                pocket_seed,
                min_affinity_mkcal: min_aff,
                pocket_atoms,
            }
        })
        .collect()
}

/// Build a custom protein target from on-chain SubmitCampaign parameters.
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

/// Deterministic integer square root (exact floor(sqrt(n))) for bit-exact CPU/GPU agreement.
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

/// Fixed-point piecewise approximation of exp(-u / 1000) scaled by 1000, for u >= 0.
/// Pure integer math so CUDA and CPU match bit-for-bit.
#[inline]
fn exp_neg_fixed(u: i64) -> i64 {
    if u <= 0 {
        return 1000;
    }
    if u >= 6000 {
        return 0;
    }
    // Rational Padé-like integer approximation: 1000 / (1 + u/1000 + u^2 / 2_000_000)
    let denom = 1000i64 + u + (u * u) / 2000;
    (1_000_000i64) / denom.max(1)
}

/// Generate deterministic ligand atoms inside the binding pocket from header_prefix + nonce.
pub fn generate_ligand(header_prefix: &[u8], target_id: &str, nonce: u64) -> (Vec<Atom3D>, [u8; 32], u8) {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"CURAHASH_LIGAND_V1");
    hasher.update(header_prefix);
    hasher.update(target_id.as_bytes());
    hasher.update(&nonce.to_le_bytes());
    let mut reader = hasher.finalize_xof();

    let mut meta = [0u8; 8];
    reader.fill(&mut meta);
    // 14 to 25 heavy atoms (classic small-molecule drug size ~180–380 Da).
    let n_atoms = 14 + (meta[0] % 12) as usize;
    let rot_bonds = 1 + (meta[1] % 7);

    // Anchor coordinates near pocket center (-2.5 A .. +2.5 A).
    let mut cx = ((meta[2] as i32) * 20) - 2550;
    let mut cy = ((meta[3] as i32) * 20) - 2550;
    let mut cz = ((meta[4] as i32) * 20) - 2550;

    let mut atoms = Vec::with_capacity(n_atoms);
    let mut enc = blake3::Hasher::new();
    enc.update(b"CURAHASH_LIGENC_V1");

    for i in 0..n_atoms {
        let mut b = [0u8; 8];
        reader.fill(&mut b);
        if i > 0 {
            // Bond step ~1.2 A .. 1.65 A in a deterministic direction.
            let dx = ((b[0] as i32) - 128) * 12;
            let dy = ((b[1] as i32) - 128) * 12;
            let dz = ((b[2] as i32) - 128) * 12;
            cx = (cx + dx).clamp(-6500, 6500);
            cy = (cy + dy).clamp(-6500, 6500);
            cz = (cz + dz).clamp(-6500, 6500);
        }
        // Drug-like atom distribution (mostly C, with N/O/F/S/charges).
        let kind = match b[3] % 20 {
            0..=10 => AtomType::Carbon,
            11..=12 => AtomType::NitrogenDonor,
            13..=14 => AtomType::OxygenAcceptor,
            15..=16 => AtomType::Hydroxyl,
            17 => AtomType::Halogen,
            18 => AtomType::Sulfur,
            _ => {
                if b[4] & 1 == 0 {
                    AtomType::PosCharge
                } else {
                    AtomType::NegCharge
                }
            }
        };
        atoms.push(Atom3D { x: cx, y: cy, z: cz, kind });
        enc.update(&cx.to_le_bytes());
        enc.update(&cy.to_le_bytes());
        enc.update(&cz.to_le_bytes());
        enc.update(&[kind as u8]);
    }

    let ligand_hash = *enc.finalize().as_bytes();
    (atoms, ligand_hash, rot_bonds)
}

/// Evaluate Vina-inspired fixed-point binding affinity (in milli-kcal/mol).
/// More negative = stronger predicted ligand-receptor binding.
pub fn score_ligand_affinity(pocket: &[Atom3D], ligand: &[Atom3D], rot_bonds: u8) -> i32 {
    let mut raw_energy: i64 = 0;

    for la in ligand {
        let lr = la.kind.vdw_radius_ma();
        for pa in pocket {
            let dx = (la.x - pa.x) as i64;
            let dy = (la.y - pa.y) as i64;
            let dz = (la.z - pa.z) as i64;
            let d2 = (dx * dx + dy * dy + dz * dz) as u64;
            // Cutoff at 8.0 Angstroms (8000^2 = 64_000_000).
            if d2 > 64_000_000 {
                continue;
            }
            let dist = isqrt_u64(d2) as i64;
            let opt = (lr + pa.kind.vdw_radius_ma()) as i64;
            let d = dist - opt; // surface distance in milli-Angstroms

            // 1. Gauss1 steric attraction: -36 * exp(-(d/500)^2)
            let g1_arg = (d * d) / 250; // scaled by 1000
            raw_energy -= (36 * exp_neg_fixed(g1_arg)) / 1000;

            // 2. Gauss2 broader steric attraction: -5 * exp(-((d-3000)/2000)^2)
            let dm3 = d - 3000;
            let g2_arg = (dm3 * dm3) / 4000;
            raw_energy -= (5 * exp_neg_fixed(g2_arg)) / 1000;

            // 3. Steric clash repulsion when d < 0: +840 * (d/1000)^2
            if d < 0 {
                raw_energy += (840 * d * d) / 1_000_000;
            }

            // 4. Hydrophobic contact reward when both hydrophobic and d < 1.5 A.
            if la.kind.is_hydrophobic() && pa.kind.is_hydrophobic() && d < 1500 {
                let ramp = if d <= 500 { 1000 } else { 1500 - d };
                raw_energy -= (35 * ramp) / 1000;
            }

            // 5. Hydrogen bond reward when donor-acceptor pair and d < 0.2 A.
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

            // 6. Electrostatic salt-bridge / repulsion term.
            let q = (la.kind.charge() * pa.kind.charge()) as i64;
            if q != 0 {
                let denom = (dist.max(2000)) / 100; // in 0.1 A
                raw_energy += (q * 4500) / denom;
            }
        }
    }

    // Conformational entropy penalty for rotatable bonds: / (1 + 0.058 * N_rot)
    let entropy_denom = 1000i64 + (rot_bonds as i64) * 58;
    let final_mkcal = (raw_energy * 5000) / entropy_denom;
    final_mkcal.clamp(-25_000, 50_000) as i32
}

/// Build a compact canonical chemical formula / fragment string for open-source export.
fn build_formula(atoms: &[Atom3D], ligand_hash: &[u8; 32]) -> String {
    let (mut c, mut n, mut o, mut f, mut s) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for a in atoms {
        match a.kind {
            AtomType::Carbon => c += 1,
            AtomType::NitrogenDonor | AtomType::PosCharge => n += 1,
            AtomType::OxygenAcceptor | AtomType::Hydroxyl | AtomType::NegCharge => o += 1,
            AtomType::Halogen => f += 1,
            AtomType::Sulfur => s += 1,
        }
    }
    // Implicit hydrogens estimate for drug-like saturation
    let h = (c * 2).saturating_add(n).saturating_sub(4).max(4);
    let mut out = format!("C{c}H{h}");
    if n > 0 { out.push_str(&format!("N{n}")); }
    if o > 0 { out.push_str(&format!("O{o}")); }
    if f > 0 { out.push_str(&format!("F{f}")); }
    if s > 0 { out.push_str(&format!("S{s}")); }
    out.push_str(&format!("#{}", &hex::encode(&ligand_hash[..4])));
    out
}

/// Full deterministic MolHash-V1 evaluation for a single `(header_prefix, target, nonce)`.
/// Used by both CPU miners and full-node `< 1 ms` block verification.
pub fn evaluate_candidate(
    header_prefix: &[u8],
    target: &ProteinTarget,
    nonce: u64,
) -> MolecularCandidate {
    let (atoms, ligand_hash, rot_bonds) = generate_ligand(header_prefix, &target.target_id, nonce);
    let affinity_mkcal = score_ligand_affinity(&target.pocket_atoms, &atoms, rot_bonds);

    let mut mw = 0u32;
    let mut hbd = 0u8;
    let mut hba = 0u8;
    for a in &atoms {
        mw += a.kind.mass_da();
        if a.kind.is_hbond_donor() {
            hbd = hbd.saturating_add(1);
        }
        if a.kind.is_hbond_acceptor() {
            hba = hba.saturating_add(1);
        }
    }
    // Add approximate implicit hydrogen mass
    mw += (atoms.len() as u32) * 2;
    // Lipinski Rule of 5 check
    let lipinski_pass = mw <= 500 && hbd <= 5 && hba <= 10;

    let mut proof_hasher = blake3::Hasher::new();
    proof_hasher.update(b"CURAHASH_PROOF_V1");
    proof_hasher.update(header_prefix);
    proof_hasher.update(target.target_id.as_bytes());
    proof_hasher.update(&nonce.to_le_bytes());
    proof_hasher.update(&ligand_hash);
    proof_hasher.update(&affinity_mkcal.to_le_bytes());
    let proof_hash = *proof_hasher.finalize().as_bytes();

    MolecularCandidate {
        target_id: target.target_id.clone(),
        nonce,
        heavy_atoms: atoms.len() as u8,
        molecular_weight_da: mw,
        hbond_donors: hbd,
        hbond_acceptors: hba,
        rotatable_bonds: rot_bonds,
        lipinski_pass,
        affinity_mkcal,
        formula: build_formula(&atoms, &ligand_hash),
        ligand_hash,
        proof_hash,
    }
}

/// Check if a 32-byte big-endian hash satisfies a 32-byte target (hash <= target).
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

/// Convert compact difficulty (`u64`, higher = harder) to a 32-byte big-endian target.
/// difficulty = 1 => very easy (first byte 0xFF); difficulty = 256 => first byte 0x00, etc.
pub fn difficulty_to_target(difficulty: u64) -> [u8; 32] {
    let diff = difficulty.max(1) as u128;
    // Target top 128 bits = u128::MAX / diff
    let top = u128::MAX / diff;
    let mut out = [0xFFu8; 32];
    out[0..16].copy_from_slice(&top.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn deterministic_evaluation_and_fast_verify() {
        let targets = genesis_targets();
        let target = &targets[0];
        let prefix = b"curahash_test_header_prefix_001";

        let t0 = Instant::now();
        let c1 = evaluate_candidate(prefix, target, 42);
        let elapsed = t0.elapsed();
        let c2 = evaluate_candidate(prefix, target, 42);

        assert_eq!(c1, c2, "MolHash-V1 must be 100% deterministic");
        assert!(elapsed.as_millis() < 50, "Verification must be sub-50ms (got {:?})", elapsed);
        assert!(c1.heavy_atoms >= 14 && c1.heavy_atoms <= 25);
        assert!(!c1.formula.is_empty());
    }

    #[test]
    fn difficulty_target_monotonic() {
        let t_easy = difficulty_to_target(1);
        let t_hard = difficulty_to_target(10_000);
        assert!(t_hard < t_easy);
    }
}
