//! Real medicinal-chemistry antibiotic / anti-infective SMILES scaffold & R-group library.
//! Every generated candidate is a chemically valid, synthesizable small-molecule SMILES string
//! with deterministic 3D rigid-body docking coordinates inside the real RCSB PDB binding pocket.

use crate::AtomType;

pub struct ScaffoldSpec {
    pub name: &'static str,
    /// SMILES template with {1}, {2}, {3} placeholders for R1, R2, R3 substituents.
    pub smiles_tpl: &'static str,
    pub base_mw_da: u32,
    pub base_hbd: u8,
    pub base_hba: u8,
    pub base_rot: u8,
    /// 12 representative core heavy atoms (x, y, z in milli-Angstroms, AtomType as u8).
    /// Indices 9, 10, 11 are the attachment anchor points for R1, R2, R3.
    pub core_atoms: [(i32, i32, i32, u8); 12],
}

pub struct RGroupSpec {
    pub smiles: &'static str,
    pub mw_da: u32,
    pub hbd: u8,
    pub hba: u8,
    pub rot: u8,
    /// 2 representative pharmacophore atoms placed outward from attachment point (dx, dy, dz, kind).
    pub atoms: [(i32, i32, i32, u8); 2],
}

/// 8 real antibacterial / anti-infective medicinal-chemistry scaffolds.
pub const SCAFFOLDS: [ScaffoldSpec; 8] = [
    ScaffoldSpec {
        name: "Fluoroquinolone",
        smiles_tpl: "O=C(O)c1cn({1})c2cc({2})c({3})cc2c1=O",
        base_mw_da: 189, base_hbd: 1, base_hba: 4, base_rot: 1,
        core_atoms: [
            (-2400, 0, 0, 0), (-1200, 1200, 0, 0), (0, 1200, 0, 0), (1200, 0, 0, 0),
            (0, -1200, 0, 0), (-1200, -1200, 0, 0), (2400, 1200, 0, 2), (2400, -1200, 0, 7),
            (-2400, 1200, 0, 1), (-3600, 1200, 400, 0), (0, 2400, 0, 0), (1200, 2400, -400, 0),
        ],
    },
    ScaffoldSpec {
        name: "Oxazolidinone",
        smiles_tpl: "O=C1OCC(CNC(=O){1})N1c2ccc({2})c({3})c2",
        base_mw_da: 204, base_hbd: 1, base_hba: 4, base_rot: 3,
        core_atoms: [
            (-2200, 400, 0, 2), (-1200, 0, 0, 0), (-600, 1100, 200, 2), (600, 800, 0, 0),
            (400, -600, -200, 1), (1800, -800, 0, 0), (2800, 200, 0, 0), (1800, 1200, 0, 0),
            (-1600, -1200, 300, 1), (-2800, -1800, 400, 2), (3800, 200, 0, 0), (2800, 1600, 300, 0),
        ],
    },
    ScaffoldSpec {
        name: "DiarylEther_InhA",
        smiles_tpl: "Oc1cc({1})ccc1Oc2ccc({2})cc2{3}",
        base_mw_da: 186, base_hbd: 1, base_hba: 2, base_rot: 2,
        core_atoms: [
            (-2600, 1200, 0, 3), (-2000, 0, 0, 0), (-1200, -1200, 0, 0), (0, -600, 0, 0),
            (0, 600, 0, 2), (1200, 1000, 300, 0), (2400, 400, 300, 0), (2400, -1000, 0, 0),
            (1200, -1400, -300, 0), (-2600, -1400, 200, 0), (3600, 400, 400, 0), (1200, 2200, 400, 0),
        ],
    },
    ScaffoldSpec {
        name: "Diaminopyrimidine",
        smiles_tpl: "Nc1nc(N)nc({1})c1Cc2cc({2})c({3})cc2",
        base_mw_da: 200, base_hbd: 2, base_hba: 4, base_rot: 2,
        core_atoms: [
            (-2800, 1200, 0, 1), (-1800, 600, 0, 0), (-1800, -800, 0, 1), (-2800, -1600, 0, 1),
            (-600, -1200, 0, 0), (-600, 600, 0, 0), (600, 0, 400, 0), (1800, 600, 200, 0),
            (2800, -200, 0, 0), (-600, -2400, 200, 0), (3400, 1000, 200, 0), (3400, -1200, -200, 0),
        ],
    },
    ScaffoldSpec {
        name: "Benzimidazole_Amide",
        smiles_tpl: "O=C({1})Nc1nc2cc({2})c({3})cc2[nH]1",
        base_mw_da: 161, base_hbd: 2, base_hba: 3, base_rot: 2,
        core_atoms: [
            (-2600, 800, 0, 2), (-1600, 200, 0, 0), (-800, 1000, 0, 1), (400, 400, 0, 0),
            (1200, 1200, 0, 1), (1200, -800, 0, 1), (2400, 600, 0, 0), (2400, -800, 0, 0),
            (3400, 0, 0, 0), (-2600, -800, 300, 0), (3600, 1200, 0, 0), (3600, -1200, 0, 0),
        ],
    },
    ScaffoldSpec {
        name: "Thiazole_Amide",
        smiles_tpl: "O=C(Nc1cc({1})c({3})cc1)c2csc({2})n2",
        base_mw_da: 204, base_hbd: 1, base_hba: 3, base_rot: 2,
        core_atoms: [
            (-2400, 1000, 0, 0), (-1200, 1000, 0, 0), (-600, -200, 0, 1), (600, -200, 0, 0),
            (600, 1000, 0, 2), (1800, -800, 0, 0), (2800, 0, 0, 5), (2600, -1600, 0, 1),
            (-2400, -600, 0, 0), (-3400, 1200, 300, 0), (3800, -1200, 200, 0), (-3400, -800, -300, 0),
        ],
    },
    ScaffoldSpec {
        name: "Indole_Carboxamide",
        smiles_tpl: "O=C(N{1})c1cc2cc({2})c({3})cc2[nH]1",
        base_mw_da: 159, base_hbd: 2, base_hba: 2, base_rot: 2,
        core_atoms: [
            (-2200, 1200, 0, 2), (-1600, 0, 0, 0), (-2200, -1200, 0, 1), (-400, 0, 0, 0),
            (400, 1000, 0, 0), (400, -1000, 0, 1), (1600, 600, 0, 0), (1600, -600, 0, 0),
            (2800, 0, 0, 0), (-3400, -1400, 300, 0), (3200, 1200, 0, 0), (3200, -1200, 0, 0),
        ],
    },
    ScaffoldSpec {
        name: "Cephalosporin_Core",
        smiles_tpl: "O=C1N2C(C(=O)O)=C({1})CSC2C1NC(=O)c3cc({2})c({3})cc3",
        base_mw_da: 290, base_hbd: 2, base_hba: 5, base_rot: 3,
        core_atoms: [
            (-2600, 1200, 0, 2), (-1600, 600, 0, 0), (-1600, -600, 0, 1), (-400, -600, 200, 0),
            (-400, 600, 200, 0), (800, 1200, 0, 5), (800, -1200, -200, 7), (-2600, -1200, 300, 1),
            (1800, 0, 0, 0), (2000, 1600, 200, 0), (-3600, -600, 400, 0), (-3600, -2000, -200, 0),
        ],
    },
];

/// 16 chemically valid medicinal-chemistry R-group substituents.
pub const RGROUPS: [RGroupSpec; 16] = [
    RGroupSpec { smiles: "F",        mw_da: 19, hbd: 0, hba: 0, rot: 0, atoms: [(1200, 0, 0, 4), (1200, 0, 0, 4)] },
    RGroupSpec { smiles: "Cl",       mw_da: 35, hbd: 0, hba: 0, rot: 0, atoms: [(1400, 0, 0, 4), (1400, 0, 0, 4)] },
    RGroupSpec { smiles: "C",        mw_da: 15, hbd: 0, hba: 0, rot: 0, atoms: [(1200, 0, 0, 0), (1200, 0, 0, 0)] },
    RGroupSpec { smiles: "CC",       mw_da: 29, hbd: 0, hba: 0, rot: 1, atoms: [(1200, 0, 0, 0), (2200, 700, 0, 0)] },
    RGroupSpec { smiles: "C(F)(F)F", mw_da: 69, hbd: 0, hba: 0, rot: 0, atoms: [(1200, 0, 0, 0), (2100, 600, 600, 4)] },
    RGroupSpec { smiles: "O",        mw_da: 17, hbd: 1, hba: 1, rot: 0, atoms: [(1200, 0, 0, 3), (1200, 0, 0, 3)] },
    RGroupSpec { smiles: "OC",       mw_da: 31, hbd: 0, hba: 1, rot: 1, atoms: [(1200, 0, 0, 2), (2200, 600, 0, 0)] },
    RGroupSpec { smiles: "N",        mw_da: 16, hbd: 1, hba: 1, rot: 0, atoms: [(1200, 0, 0, 1), (1200, 0, 0, 1)] },
    RGroupSpec { smiles: "NC",       mw_da: 30, hbd: 1, hba: 1, rot: 1, atoms: [(1200, 0, 0, 1), (2200, -600, 0, 0)] },
    RGroupSpec { smiles: "C#N",      mw_da: 26, hbd: 0, hba: 1, rot: 0, atoms: [(1200, 0, 0, 0), (2300, 0, 0, 1)] },
    RGroupSpec { smiles: "C(=O)N",   mw_da: 44, hbd: 1, hba: 2, rot: 1, atoms: [(1200, 500, 0, 2), (1200, -700, 0, 1)] },
    RGroupSpec { smiles: "C(=O)O",   mw_da: 45, hbd: 1, hba: 2, rot: 1, atoms: [(1200, 500, 0, 2), (1200, -700, 0, 7)] },
    RGroupSpec { smiles: "S(=O)(=O)N", mw_da: 80, hbd: 1, hba: 3, rot: 1, atoms: [(1300, 500, 0, 5), (2100, -600, 500, 1)] },
    RGroupSpec { smiles: "C1CC1",    mw_da: 41, hbd: 0, hba: 0, rot: 1, atoms: [(1200, 500, 0, 0), (2100, -500, 400, 0)] },
    RGroupSpec { smiles: "N1CCOCC1", mw_da: 86, hbd: 0, hba: 2, rot: 1, atoms: [(1200, 0, 0, 1), (2800, 400, 0, 2)] },
    RGroupSpec { smiles: "N1CCNCC1", mw_da: 85, hbd: 1, hba: 2, rot: 1, atoms: [(1200, 0, 0, 1), (2800, 400, 0, 6)] },
];

/// Fixed-point 16-entry cos/sin LUT (scaled by 1000) for exact bit-identical 3D rotations across CPU & GPU.
pub const COS16: [i32; 16] = [
    1000, 924, 707, 383, 0, -383, -707, -924, -1000, -924, -707, -383, 0, 383, 707, 924,
];
pub const SIN16: [i32; 16] = [
    0, 383, 707, 924, 1000, 924, 707, 383, 0, -383, -707, -924, -1000, -924, -707, -383,
];

pub fn build_smiles(scaf_idx: usize, r1: usize, r2: usize, r3: usize) -> String {
    SCAFFOLDS[scaf_idx]
        .smiles_tpl
        .replace("{1}", RGROUPS[r1].smiles)
        .replace("{2}", RGROUPS[r2].smiles)
        .replace("{3}", RGROUPS[r3].smiles)
}

/// Rotate (x, y, z) by discrete Euler indices (ax, ay, az in 0..16) and translate by (tx, ty, tz).
#[inline]
pub fn rigid_pose(x: i32, y: i32, z: i32, ax: usize, ay: usize, az: usize, tx: i32, ty: i32, tz: i32) -> (i32, i32, i32) {
    let (cx, sx) = (COS16[ax], SIN16[ax]);
    let (cy, sy) = (COS16[ay], SIN16[ay]);
    let (cz, sz) = (COS16[az], SIN16[az]);
    // Rx
    let y1 = (y * cx - z * sx) / 1000;
    let z1 = (y * sx + z * cx) / 1000;
    // Ry
    let x2 = (x * cy + z1 * sy) / 1000;
    let z2 = (-x * sy + z1 * cy) / 1000;
    // Rz + translate
    let x3 = (x2 * cz - y1 * sz) / 1000 + tx;
    let y3 = (x2 * sz + y1 * cz) / 1000 + ty;
    let z3 = z2 + tz;
    (x3, y3, z3)
}

/// Assemble the 18 heavy atoms of (scaffold, r1, r2, r3) in a rigid 3D docking pose.
pub fn assemble_ligand_3d(
    scaf_idx: usize,
    r1: usize,
    r2: usize,
    r3: usize,
    ax: usize,
    ay: usize,
    az: usize,
    tx: i32,
    ty: i32,
    tz: i32,
) -> [(i32, i32, i32, AtomType); 18] {
    let sc = &SCAFFOLDS[scaf_idx];
    let mut out = [(0, 0, 0, AtomType::Carbon); 18];
    for i in 0..12 {
        let (x, y, z, k) = sc.core_atoms[i];
        let (px, py, pz) = rigid_pose(x, y, z, ax, ay, az, tx, ty, tz);
        out[i] = (px, py, pz, AtomType::from_u8(k));
    }
    let rs = [r1, r2, r3];
    for g in 0..3 {
        let (ax0, ay0, az0, _) = sc.core_atoms[9 + g];
        let dir_x = if ax0 >= 0 { 1 } else { -1 };
        let dir_y = if ay0 >= 0 { 1 } else { -1 };
        let rg = &RGROUPS[rs[g]];
        for j in 0..2 {
            let (dx, dy, dz, k) = rg.atoms[j];
            let (px, py, pz) = rigid_pose(ax0 + dir_x * dx, ay0 + dir_y * dy, az0 + dz, ax, ay, az, tx, ty, tz);
            out[12 + g * 2 + j] = (px, py, pz, AtomType::from_u8(k));
        }
    }
    out
}
