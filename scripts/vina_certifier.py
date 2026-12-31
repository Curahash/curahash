#!/usr/bin/env python3
"""
CuraHash — Certifieur v3 (Strict In-Silico Scientific Validation Pipeline for MolHash-V3)
Completely isolated from V2 (vina_certifier.py).
Upgrades over v2 (addressing independent audit findings):
  1. Explicit polar hydrogens (HD) on all receptors via RDKit + AutoDock4 atom typing
  2. Open-cleft pocket centering for apo targets (1VQQ, 3UE3, 5E1L, 2FOM) — zero buried boxes
  3. Positive-control redocking with official RCSB CCD bond orders + fresh ETKDGv3 conformer
     + true symmetry-aware heavy-atom RMSD (rdMolAlign.CalcRMS, < 2.0 A required)
  4. True geometric H-bonds (D-A <= 3.5 A AND D-H...A angle >= 120 deg using explicit HD atoms)
  5. Actual docked 3D coordinates written into each downloadable .sdf pose file
  6. Multi-seed reproducibility (3 independent Vina seeds: 42, 137, 2025; exhaustiveness=12) + Vinardo
  7. Negative-control decoy baseline (10 diverse ~350 Da drug-like decoys per target)
  8. Strict gating: lab_certified=True ONLY when target positive control passes (< 2.0 A RMSD),
     all MedChem filters pass, 0 clashes, multi-seed Vina/Vinardo pass, and candidate beats
     the target's decoy baseline by >= 0.5 kcal/mol.
NOTE: Computational (in silico) certification only — NEVER EXPERIMENTALLY_VALIDATED.
"""
import csv, hashlib, io, json, math, os, signal, sys, time, urllib.request
import numpy as np
from rdkit import Chem, RDConfig, RDLogger, __version__ as rdkit_version
from rdkit.Chem import AllChem, Descriptors, QED, FilterCatalog, inchi, rdMolAlign
from meeko import MoleculePreparation, PDBQTWriterLegacy, PDBQTMolecule, RDKitMolCreate
import vina as vina_pkg
from vina import Vina

sys.path.append(os.path.join(RDConfig.RDContribDir, "SA_Score"))
import sascorer

RDLogger.DisableLog("rdApp.*")

NODE_URL = os.environ.get("CURA_NODE_URL", "http://127.0.0.1:18352")
PDB_DIR = os.environ.get("CURA_PDB_DIR", "/home/aque/curahash/data_pdb")
OUT_DIR = os.environ.get("CURA_CERT_DIR", "/var/lib/curahash/testnet_v3/certified")
PER_TARGET = int(os.environ.get("CURA_CERT_PER_TARGET", "10"))
VINA_SEEDS = (42, 137, 2025)
VINA_CPU = max(1, int(os.environ.get("CURA_VINA_CPU", "0")) or (os.cpu_count() or 2))
DOCK_TIMEOUT_SEC = int(os.environ.get("CURA_DOCK_TIMEOUT_SEC", "90"))
FAST_PREFILTER = os.environ.get("CURA_FAST_PREFILTER", "1") != "0"

class _DockTimeout(Exception):
    pass

def _alarm_handler(_signum, _frame):
    raise _DockTimeout(f"Per-molecule docking exceeded {DOCK_TIMEOUT_SEC}s timeout")
os.makedirs(OUT_DIR, exist_ok=True)

p_pains = FilterCatalog.FilterCatalogParams()
p_pains.AddCatalog(FilterCatalog.FilterCatalogParams.FilterCatalogs.PAINS)
cat_pains = FilterCatalog.FilterCatalog(p_pains)

p_brenk = FilterCatalog.FilterCatalogParams()
p_brenk.AddCatalog(FilterCatalog.FilterCatalogParams.FilterCatalogs.BRENK)
cat_brenk = FilterCatalog.FilterCatalog(p_brenk)

AROM_RES = {"PHE", "TYR", "TRP", "HIS"}
AROM_ATOMS = {"CG", "CD1", "CD2", "CE1", "CE2", "CE3", "CZ", "CZ2", "CZ3", "CH2", "NE1", "ND1", "NE2"}

# 10 diverse ~350 Da drug-like negative-control decoys (standard FDA/ZINC-like scaffolds)
DECOY_SMILES = [
    ("Decoy_Ibuprofen_Amide",   "CC(C)Cc1ccc(C(C)C(=O)NCc2ccccc2)cc1"),
    ("Decoy_Naproxen_Morph",    "COc1ccc2cc(C(C)C(=O)N3CCOCC3)ccc2c1"),
    ("Decoy_Caffeine_Benzyl",   "Cn1c(=O)c2c(ncn2Cc2ccccc2)n(C)c1=O"),
    ("Decoy_Piperazine_Benz",   "COc1ccc(C(=O)N2CCN(c3ccccc3)CC2)cc1"),
    ("Decoy_Indole_Ester",      "CCOC(=O)c1cc2ccccc2n1Cc1ccc(F)cc1"),
    ("Decoy_Pyridine_Sulfon",   "Cc1ccc(S(=O)(=O)Nc2ccc(OC)nc2)cc1"),
    ("Decoy_Morpholine_Urea",   "O=C(Nc1ccc(Cl)cc1)N1CCN(C(=O)C2CC2)CC1"),
    ("Decoy_Quinoline_Amine",   "CCc1nc2ccccc2cc1NC(=O)c1ccco1"),
    ("Decoy_Thiazole_Amide",    "Cc1nc(NC(=O)c2ccc(C)cc2)sc1-c1ccccc1"),
    ("Decoy_Benzimidazole_Et",  "CCc1nc2ccc(C(=O)N3CCCC3)cc2n1Cc1ccccc1"),
]

# (pdb_id, chain, cofactors, center_mode, center_spec, description)
TARGETS = {
    "TARGET-001": ("1VQQ", "A", (),        "cleft", (403, 406, 462, 597), "MRSA PBP2a (Ser403 open cleft)"),
    "TARGET-002": ("4TZK", "A", ("NAD",),  "het",   ("641",),             "MDR-TB InhA (holo +NAD, 641 site)"),
    "TARGET-003": ("3QGT", "A", ("NDP",),  "het",   ("CP6",),             "Malaria PfDHFR (holo +NDP, CP6 site)"),
    "TARGET-004": ("3UE3", "A", (),        "cleft", (336, 339, 394, 526), "A. baumannii PBP3 (Ser336 open cleft)"),
    "TARGET-005": ("3UHM", "A", ("ZN",),   "het",   ("RFN",),             "P. aeruginosa LpxC (holo +ZN, RFN site)"),
    "TARGET-006": ("5E1L", "A", (),        "cleft", (70, 73, 130, 234),   "K. pneumoniae KPC-2 (Ser70 open cleft)"),
    "TARGET-007": ("4K4O", "A", (),        "het",   ("DOO",),             "E. coli DNA Gyrase B (DOO ATP site)"),
    "TARGET-008": ("6LU7", "A", (),        "chn",   ("C",),               "SARS-CoV-2 Mpro (N3 / Cys145 site)"),
    "TARGET-009": ("2FOM", "B", (),        "cleft", (51, 75, 135),        "Dengue NS2B-NS3 (His51/Ser135 open cleft)"),
    "TARGET-010": ("3IUT", "A", (),        "het",   ("KB2",),             "T. cruzi Cruzain (KB2 covalent site)"),
}


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def fetch_ccd_smiles(comp_id):
    cache = os.path.join(PDB_DIR, f"ccd_{comp_id}.smi")
    if os.path.exists(cache):
        return open(cache).read().strip()
    url = f"https://data.rcsb.org/rest/v1/core/chemcomp/{comp_id}"
    data = json.loads(urllib.request.urlopen(url, timeout=15).read().decode())
    smi = None
    for d in data.get("pdbx_chem_comp_descriptor", []):
        if d.get("type") == "SMILES_CANONICAL" and d.get("program") == "OpenEye OEToolkits":
            smi = d.get("descriptor")
            break
    if not smi:
        for d in data.get("pdbx_chem_comp_descriptor", []):
            if "SMILES" in d.get("type", ""):
                smi = d.get("descriptor")
                break
    if smi:
        open(cache, "w").write(smi)
    return smi


def pdb_to_pdbqt_polar_h(pdb_path, out_path, chain, cofactors):
    """Prepare holo receptor PDBQT with explicit polar hydrogens (HD) and AutoDock4 atom types."""
    cof_set = set(cofactors)
    prot_lines, cof_lines = [], []
    for line in open(pdb_path):
        if line.startswith("ATOM  ") and line[21] == chain and line[16] in (" ", "A"):
            elem = (line[76:78].strip() or line[12:16].strip()[0]).upper()
            if elem != "H":
                prot_lines.append(line)
        elif line.startswith("HETATM") and line[21] == chain and line[17:20].strip() in cof_set and line[16] in (" ", "A"):
            elem = (line[76:78].strip() or line[12:16].strip()[0]).upper()
            if elem != "H":
                cof_lines.append(line)

    mol = Chem.MolFromPDBBlock("".join(prot_lines), sanitize=False, removeHs=True)
    try:
        Chem.SanitizeMol(mol, Chem.SanitizeFlags.SANITIZE_ALL ^ Chem.SanitizeFlags.SANITIZE_PROPERTIES)
    except Exception:
        mol.UpdatePropertyCache(strict=False)
    mol_h = Chem.AddHs(mol, addCoords=True, onlyOnAtoms=[
        a.GetIdx() for a in mol.GetAtoms() if a.GetAtomicNum() in (7, 8, 16)
    ])

    out_lines = []
    rec_heavy = []   # (elem, x, y, z)
    rec_donors = []  # (dx, dy, dz, hx, hy, hz)
    rec_acc = []     # (x, y, z)
    hd_count = 0
    atom_serial = 1
    conf = mol_h.GetConformer()

    for a in mol_h.GetAtoms():
        z = a.GetAtomicNum()
        pos = conf.GetAtomPosition(a.GetIdx())
        info = a.GetPDBResidueInfo()
        if z == 1:
            nbr = a.GetNeighbors()[0] if a.GetNeighbors() else None
            if nbr is None or nbr.GetAtomicNum() not in (7, 8, 16):
                continue
            npos = conf.GetAtomPosition(nbr.GetIdx())
            rec_donors.append((npos.x, npos.y, npos.z, pos.x, pos.y, pos.z))
            ninfo = nbr.GetPDBResidueInfo()
            res = ninfo.GetResidueName().strip() if ninfo else "UNK"
            rnum = ninfo.GetResidueNumber() if ninfo else 1
            aname, ad = " H  ", "HD"
            hd_count += 1
        else:
            res = info.GetResidueName().strip() if info else "UNK"
            rnum = info.GetResidueNumber() if info else 1
            aname = info.GetName() if info else f" {a.GetSymbol():<2s} "
            an_s = aname.strip()
            rec_heavy.append((a.GetSymbol().upper(), pos.x, pos.y, pos.z))
            if z == 6:
                ad = "A" if (a.GetIsAromatic() or (res in AROM_RES and an_s in AROM_ATOMS)) else "C"
            elif z == 7:
                has_h = any(n.GetAtomicNum() == 1 for n in a.GetNeighbors())
                ad = "N" if has_h else "NA"
                if ad == "NA":
                    rec_acc.append((pos.x, pos.y, pos.z))
            elif z == 8:
                ad = "OA"
                rec_acc.append((pos.x, pos.y, pos.z))
            elif z == 16:
                ad = "SA"
            else:
                ad = a.GetSymbol()
        out_lines.append(
            f"ATOM  {atom_serial:5d} {aname:<4s} {res:>3s} {chain}{rnum:4d}    "
            f"{pos.x:8.3f}{pos.y:8.3f}{pos.z:8.3f}  1.00  0.00    +0.000 {ad:<2s}\n"
        )
        atom_serial += 1

    for line in cof_lines:
        elem = (line[76:78].strip() or line[12:16].strip()[0]).upper()
        x, y, zc = float(line[30:38]), float(line[38:46]), float(line[46:54])
        ad = {"O": "OA", "N": "NA", "S": "SA", "ZN": "Zn"}.get(elem, elem)
        out_lines.append(f"{line[:54].ljust(54)}{line[54:66].ljust(12)}    +0.000 {ad:<2s}\n")
        rec_heavy.append((elem, x, y, zc))
        if ad in ("OA", "NA"):
            rec_acc.append((x, y, zc))

    with open(out_path, "w") as f:
        f.writelines(out_lines)
    return {
        "heavy": np.array([[x, y, z] for _, x, y, z in rec_heavy], dtype=np.float64),
        "donors": rec_donors,
        "acceptors": np.array(rec_acc, dtype=np.float64) if rec_acc else np.zeros((0, 3)),
        "hd_count": hd_count,
    }


def pocket_center(pdb_path, chain, mode, spec):
    if mode == "het":
        pts, first_rs = [], None
        for line in open(pdb_path):
            if line.startswith("HETATM") and line[21] == chain and line[17:20].strip() in spec and line[16] in (" ", "A"):
                elem = (line[76:78].strip() or line[12:16].strip()[0]).upper()
                if elem == "H":
                    continue
                rs = line[22:26].strip()
                if first_rs is None:
                    first_rs = rs
                if rs == first_rs:
                    pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
        return [round(sum(p[i] for p in pts) / len(pts), 3) for i in range(3)]
    elif mode == "chn":
        pts = [
            (float(l[30:38]), float(l[38:46]), float(l[46:54]))
            for l in open(pdb_path)
            if (l.startswith("ATOM  ") or l.startswith("HETATM")) and l[21] in spec and l[16] in (" ", "A")
        ]
        return [round(sum(p[i] for p in pts) / len(pts), 3) for i in range(3)]
    else:  # "cleft": find open solvent-accessible cavity adjacent to catalytic sidechains
        all_pts, cat_pts = [], []
        for line in open(pdb_path):
            if line.startswith("ATOM  ") and line[21] == chain and line[16] in (" ", "A"):
                x, y, z = float(line[30:38]), float(line[38:46]), float(line[46:54])
                all_pts.append((x, y, z))
                try:
                    rn = int(line[22:26])
                except ValueError:
                    continue
                if rn in spec and line[12:16].strip() in ("OG", "SG", "NE2", "ND1", "OD1", "OD2", "NZ", "CB", "CA"):
                    cat_pts.append((x, y, z))
        all_arr = np.array(all_pts)
        cat_ctr = np.array(cat_pts).mean(axis=0)
        best_pt, best_clear = cat_ctr, -1.0
        for dx in np.linspace(-6, 6, 13):
            for dy in np.linspace(-6, 6, 13):
                for dz in np.linspace(-6, 6, 13):
                    pt = cat_ctr + np.array([dx, dy, dz])
                    if np.linalg.norm(pt - cat_ctr) > 6.0:
                        continue
                    dists = np.linalg.norm(all_arr - pt, axis=1)
                    clearance = float(dists.min())
                    if int((dists < 8.0).sum()) >= 25 and clearance > best_clear:
                        best_clear = clearance
                        best_pt = pt
        return [round(float(v), 3) for v in best_pt]


def geometric_interactions(dock_rdkit_mol, rec_info):
    """True geometric H-bond count (D-A <= 3.5 A AND D-H...A angle >= 120 deg) + steric clashes (< 2.2 A)."""
    conf = dock_rdkit_mol.GetConformer()
    rec_heavy = rec_info["heavy"]
    rec_acc = rec_info["acceptors"]
    rec_donors = rec_info["donors"]

    lig_heavy_pts = []
    lig_acc_pts = []
    lig_donors = []  # (D, H)
    for a in dock_rdkit_mol.GetAtoms():
        z = a.GetAtomicNum()
        pos = conf.GetAtomPosition(a.GetIdx())
        pt = np.array([pos.x, pos.y, pos.z], dtype=np.float64)
        if z > 1:
            lig_heavy_pts.append(pt)
            if z in (7, 8):
                lig_acc_pts.append(pt)
        elif z == 1:
            nbr = a.GetNeighbors()[0] if a.GetNeighbors() else None
            if nbr is not None and nbr.GetAtomicNum() in (7, 8, 16):
                npos = conf.GetAtomPosition(nbr.GetIdx())
                lig_donors.append((np.array([npos.x, npos.y, npos.z]), pt))

    clashes = 0
    for pt in lig_heavy_pts:
        if len(rec_heavy) > 0:
            d2 = np.sum((rec_heavy - pt) ** 2, axis=1)
            clashes += int((d2 < 2.2 * 2.2).sum())

    hbonds = 0
    # 1) Ligand donor -> Receptor acceptor
    if len(rec_acc) > 0:
        for d_pt, h_pt in lig_donors:
            da_vec = rec_acc - d_pt
            da_dist = np.linalg.norm(da_vec, axis=1)
            for idx in np.where(da_dist <= 3.5)[0]:
                v1 = d_pt - h_pt
                v2 = rec_acc[idx] - h_pt
                n1, n2 = np.linalg.norm(v1), np.linalg.norm(v2)
                if n1 > 1e-3 and n2 > 1e-3:
                    cos_a = float(np.clip(np.dot(v1, v2) / (n1 * n2), -1.0, 1.0))
                    if math.degrees(math.acos(cos_a)) >= 120.0:
                        hbonds += 1

    # 2) Receptor donor -> Ligand acceptor
    if lig_acc_pts:
        lig_acc = np.array(lig_acc_pts)
        for dx, dy, dz, hx, hy, hz in rec_donors:
            d_pt = np.array([dx, dy, dz])
            h_pt = np.array([hx, hy, hz])
            da_dist = np.linalg.norm(lig_acc - d_pt, axis=1)
            for idx in np.where(da_dist <= 3.5)[0]:
                v1 = d_pt - h_pt
                v2 = lig_acc[idx] - h_pt
                n1, n2 = np.linalg.norm(v1), np.linalg.norm(v2)
                if n1 > 1e-3 and n2 > 1e-3:
                    cos_a = float(np.clip(np.dot(v1, v2) / (n1 * n2), -1.0, 1.0))
                    if math.degrees(math.acos(cos_a)) >= 120.0:
                        hbonds += 1

    return hbonds, clashes


def smi_to_pdbqt(smi, seed=42):
    mol = Chem.MolFromSmiles(smi)
    if mol is None:
        return None, None
    mh = Chem.AddHs(mol)
    p = AllChem.ETKDGv3()
    p.randomSeed = seed
    if AllChem.EmbedMolecule(mh, p) != 0:
        if AllChem.EmbedMolecule(mh, randomSeed=seed) != 0:
            return None, None
    try:
        AllChem.MMFFOptimizeMolecule(mh, maxIters=200)
    except Exception:
        pass
    prep = MoleculePreparation()
    setups = prep.prepare(mh)
    qt_str, ok, _ = PDBQTWriterLegacy.write_string(setups[0])
    return (mol, qt_str) if ok else (None, None)


def run_positive_control(tid, pdb_path, chain, resname, rec_qt, ctr):
    lig_lines, first_rs = [], None
    for l in open(pdb_path):
        if l.startswith("HETATM") and l[21] == chain and l[17:20].strip() == resname and l[16] in (" ", "A"):
            elem = (l[76:78].strip() or l[12:16].strip()[0]).upper()
            if elem == "H":
                continue
            rs = l[22:26].strip()
            if first_rs is None:
                first_rs = rs
            if rs == first_rs:
                lig_lines.append(l)
    if len(lig_lines) < 6:
        return None
    ccd_smi = fetch_ccd_smiles(resname)
    if not ccd_smi:
        return None
    tmpl = Chem.MolFromSmiles(ccd_smi)
    crys_raw = Chem.MolFromPDBBlock("".join(lig_lines), sanitize=False, removeHs=True)
    if tmpl is None or crys_raw is None:
        return None
    crys = AllChem.AssignBondOrdersFromTemplate(tmpl, crys_raw)
    _, qt_str = smi_to_pdbqt(ccd_smi, seed=42)
    if not qt_str:
        return None
    v = Vina(sf_name="vina", cpu=16, seed=42, verbosity=0)
    v.set_receptor(rec_qt)
    v.compute_vina_maps(center=ctr, box_size=[20, 20, 20])
    v.set_ligand_from_string(qt_str)
    v.dock(exhaustiveness=16, n_poses=3)
    score = round(float(v.energies(n_poses=1)[0][0]), 2)
    pose_qt = v.poses(n_poses=1)
    pmol = PDBQTMolecule(pose_qt)
    dock_rd = RDKitMolCreate.from_pdbqt_mol(pmol)[0]
    rmsd = round(float(rdMolAlign.CalcRMS(Chem.RemoveHs(dock_rd), Chem.RemoveHs(crys))), 3)
    return {
        "ligand": resname,
        "ccd_smiles": ccd_smi,
        "vina_kcal": score,
        "rmsd_a": rmsd,
        "rmsd_method": "RDKit rdMolAlign.CalcRMS (symmetry-aware heavy-atom, in-place)",
        "passed": rmsd < 2.0,
    }


def run_decoy_baseline(tid, rec_qt, ctr):
    v = Vina(sf_name="vina", cpu=16, seed=42, verbosity=0)
    v.set_receptor(rec_qt)
    v.compute_vina_maps(center=ctr, box_size=[22, 22, 22])
    vr = Vina(sf_name="vinardo", cpu=16, seed=42, verbosity=0)
    vr.set_receptor(rec_qt)
    vr.compute_vina_maps(center=ctr, box_size=[22, 22, 22])
    v_scores, vr_scores = [], []
    for name, smi in DECOY_SMILES:
        _, qt = smi_to_pdbqt(smi, seed=42)
        if not qt:
            continue
        v.set_ligand_from_string(qt)
        v.dock(exhaustiveness=8, n_poses=1)
        v_scores.append(float(v.energies(n_poses=1)[0][0]))
        vr.set_ligand_from_string(qt)
        vr.dock(exhaustiveness=8, n_poses=1)
        vr_scores.append(float(vr.energies(n_poses=1)[0][0]))
    return {
        "n_decoys": len(v_scores),
        "vina_mean": round(float(np.mean(v_scores)), 2),
        "vina_std": round(float(np.std(v_scores)), 2),
        "vinardo_mean": round(float(np.mean(vr_scores)), 2),
        "vinardo_std": round(float(np.std(vr_scores)), 2),
    }


def certify_all():
    raw = urllib.request.urlopen(f"{NODE_URL}/api/discoveries.csv", timeout=20).read().decode()
    rows = list(csv.DictReader(io.StringIO(raw)))
    print(f"[Certifieur v3] Fetched {len(rows)} live discoveries from {NODE_URL}")

    cache_path = os.path.join(OUT_DIR, "target_validation_v3.json")
    t_cache = {}
    if os.path.exists(cache_path):
        try:
            t_cache = json.loads(open(cache_path).read())
        except Exception:
            t_cache = {}

    rec_info_map = {}
    rec_meta = {}
    positive_controls = {}
    decoy_baselines = {}
    vina_engines = {}   # tid -> [Vina(seed) for seed in VINA_SEEDS]
    vinardo_engines = {}

    for tid, (pdb_id, chain, cofactors, mode, spec, desc) in TARGETS.items():
        pdb_path = os.path.join(PDB_DIR, f"{pdb_id}.pdb")
        if not os.path.exists(pdb_path):
            urllib.request.urlretrieve(f"https://files.rcsb.org/download/{pdb_id}.pdb", pdb_path)
        pdb_hash = sha256_file(pdb_path)
        rec_qt = os.path.join(PDB_DIR, f"{pdb_id}_holo_v3_hd.pdbqt")
        rec_info = pdb_to_pdbqt_polar_h(pdb_path, rec_qt, chain, cofactors)
        rec_info_map[tid] = rec_info
        ctr = pocket_center(pdb_path, chain, mode, spec)

        v_list = []
        for sd in VINA_SEEDS:
            v = Vina(sf_name="vina", cpu=16, seed=sd, verbosity=0)
            v.set_receptor(rec_qt)
            v.compute_vina_maps(center=ctr, box_size=[22, 22, 22])
            v_list.append(v)
        vina_engines[tid] = v_list

        vr = Vina(sf_name="vinardo", cpu=16, seed=42, verbosity=0)
        vr.set_receptor(rec_qt)
        vr.compute_vina_maps(center=ctr, box_size=[22, 22, 22])
        vinardo_engines[tid] = vr

        rec_meta[tid] = {
            "pdb_id": pdb_id,
            "pdb_sha256": pdb_hash,
            "target_desc": desc,
            "chain": chain,
            "cofactors_retained": list(cofactors),
            "polar_hd_atoms": rec_info["hd_count"],
            "box_center": ctr,
            "box_size": [22, 22, 22],
        }

        cached = t_cache.get(tid, {})
        if cached.get("pdb_sha256") == pdb_hash and cached.get("box_center") == ctr and "decoy_baseline" in cached:
            if cached.get("positive_control"):
                positive_controls[tid] = cached["positive_control"]
            decoy_baselines[tid] = cached["decoy_baseline"]
        else:
            pc = None
            if mode == "het":
                pc = run_positive_control(tid, pdb_path, chain, spec[0], rec_qt, ctr)
                if pc:
                    pc["pdb_id"] = pdb_id
                    pc["pdb_sha256"] = pdb_hash
                    positive_controls[tid] = pc
                    print(f"  [CTRL {tid}/{pdb_id}] {pc['ligand']} Sym-RMSD={pc['rmsd_a']:.3f} A ({'PASS' if pc['passed'] else 'FAIL'}) Vina={pc['vina_kcal']:.2f}")
            db = run_decoy_baseline(tid, rec_qt, ctr)
            decoy_baselines[tid] = db
            print(f"  [DECOYS {tid}/{pdb_id}] n={db['n_decoys']} Vina={db['vina_mean']:.2f}+/-{db['vina_std']:.2f} Vinardo={db['vinardo_mean']:.2f}+/-{db['vinardo_std']:.2f}")
            t_cache[tid] = {
                "pdb_sha256": pdb_hash,
                "box_center": ctr,
                "positive_control": pc,
                "decoy_baseline": db,
            }

    open(cache_path, "w").write(json.dumps(t_cache, indent=2))

    # Load existing certified cache so already-docked molecules are never recomputed
    idx_path = os.path.join(OUT_DIR, "index.json")
    existing_by_hash = {}
    if os.path.exists(idx_path):
        try:
            for rec in json.loads(open(idx_path).read()).get("molecules", []):
                lh = rec.get("ligand_hash")
                if lh and os.path.exists(os.path.join(OUT_DIR, f"{lh}.sdf")):
                    existing_by_hash[lh] = rec
        except Exception:
            pass

    # Fast <5ms RDKit MedChem pre-filter + InChIKey deduplication (all scientific thresholds unchanged)
    clean_rows, other_rows = [], []
    seen_ik = set()
    for r in rows:
        tid = r["target_id"]
        if tid not in TARGETS or "|" not in r["formula"]:
            continue
        scaf, smi = [x.strip() for x in r["formula"].split("|", 1)]
        m = Chem.MolFromSmiles(smi)
        if m is None:
            continue
        ik_key = (tid, inchi.MolToInchiKey(m))
        if ik_key in seen_ik:
            continue
        seen_ik.add(ik_key)
        ok_mc = (
            Descriptors.MolWt(m) <= 500.0 and Descriptors.MolLogP(m) <= 5.0
            and Descriptors.NumHDonors(m) <= 5 and Descriptors.NumHAcceptors(m) <= 10
            and Descriptors.TPSA(m) <= 140.0 and Descriptors.NumRotatableBonds(m) <= 10
            and not cat_pains.HasMatch(m) and not cat_brenk.HasMatch(m)
            and float(sascorer.calculateScore(m)) <= 4.5
        )
        if ok_mc:
            clean_rows.append((tid, scaf, smi, r))
        elif not FAST_PREFILTER:
            other_rows.append((tid, scaf, smi, r))
    picked = []
    counts = {t: 0 for t in TARGETS}
    for item in clean_rows + other_rows:
        tid = item[0]
        if counts[tid] >= PER_TARGET:
            continue
        counts[tid] += 1
        picked.append(item)

    certified = []
    if hasattr(signal, "SIGALRM"):
        signal.signal(signal.SIGALRM, _alarm_handler)
    for tid, scaf, smi, row in picked:
        lhash_pre = row["ligand_hash"]
        if lhash_pre in existing_by_hash:
            certified.append(existing_by_hash[lhash_pre])
            continue
        if hasattr(signal, "SIGALRM") and DOCK_TIMEOUT_SEC > 0:
            signal.alarm(DOCK_TIMEOUT_SEC)
        try:
            mol, qt_str = smi_to_pdbqt(smi, seed=42)
        except _DockTimeout as te:
            print(f"  [TIMEOUT] {tid} {lhash_pre[:12]}: {te}")
            continue
        finally:
            if hasattr(signal, "SIGALRM"):
                signal.alarm(0)
        if mol is None or not qt_str:
            continue
        ik = inchi.MolToInchiKey(mol)
        mw = round(Descriptors.MolWt(mol), 2)
        logp = round(Descriptors.MolLogP(mol), 2)
        tpsa = round(Descriptors.TPSA(mol), 1)
        hbd = int(Descriptors.NumHDonors(mol))
        hba = int(Descriptors.NumHAcceptors(mol))
        rot = int(Descriptors.NumRotatableBonds(mol))
        qed_v = round(QED.qed(mol), 3)
        sa_v = round(float(sascorer.calculateScore(mol)), 2)
        lipinski = (mw <= 500.0 and logp <= 5.0 and hbd <= 5 and hba <= 10)
        veber = (tpsa <= 140.0 and rot <= 10)
        pains_ok = not cat_pains.HasMatch(mol)
        brenk_ok = not cat_brenk.HasMatch(mol)
        sa_ok = sa_v <= 4.5

        # Multi-seed Vina docking (3 seeds, exhaustiveness=12) + Vinardo under strict timeout
        if hasattr(signal, "SIGALRM") and DOCK_TIMEOUT_SEC > 0:
            signal.alarm(DOCK_TIMEOUT_SEC)
        try:
            seed_scores = []
            best_pose_qt = None
            best_score = 1e9
            for v in vina_engines[tid]:
                v.set_ligand_from_string(qt_str)
                v.dock(exhaustiveness=12, n_poses=1)
                sc = float(v.energies(n_poses=1)[0][0])
                seed_scores.append(round(sc, 2))
                if sc < best_score:
                    best_score = sc
                    best_pose_qt = v.poses(n_poses=1)
            vina_mean = round(float(np.mean(seed_scores)), 2)
            vina_std = round(float(np.std(seed_scores)), 2)

            # True docked 3D RDKit molecule with explicit H for geometric H-bonds & SDF export
            pmol = PDBQTMolecule(best_pose_qt)
            docked_rd = RDKitMolCreate.from_pdbqt_mol(pmol)[0]
            hbonds, clashes = geometric_interactions(docked_rd, rec_info_map[tid])

            # Vinardo consensus
            vr = vinardo_engines[tid]
            vr.set_ligand_from_string(qt_str)
            vr.dock(exhaustiveness=12, n_poses=1)
            vinardo_kcal = round(float(vr.energies(n_poses=1)[0][0]), 2)
        except _DockTimeout as te:
            print(f"  [TIMEOUT] {tid} {lhash_pre[:12]}: {te}")
            continue
        finally:
            if hasattr(signal, "SIGALRM"):
                signal.alarm(0)

        pc = positive_controls.get(tid)
        pc_passed = bool(pc and pc.get("passed"))
        db = decoy_baselines[tid]
        enrichment_vina = round(vina_mean - db["vina_mean"], 2)
        beats_decoys = vina_mean <= (db["vina_mean"] - 0.5)
        reproducible = vina_std <= 0.5

        lab_pass = bool(
            pc_passed
            and lipinski and veber and pains_ok and brenk_ok and sa_ok
            and clashes == 0
            and vina_mean <= -7.0 and vinardo_kcal <= -5.5
            and beats_decoys and reproducible
        )
        tier = "COMPUTATIONALLY_VALIDATED" if lab_pass else ("DOCKED_CONTROL_VALIDATED" if pc_passed else "DOCKED_UNVALIDATED_POCKET")

        lhash = row["ligand_hash"]
        meta = rec_meta[tid]
        docked_rd.SetProp("_Name", f"{scaf}_{lhash[:12]}")
        docked_rd.SetProp("SMILES", smi)
        docked_rd.SetProp("INCHIKEY", ik)
        docked_rd.SetProp("TARGET_ID", tid)
        docked_rd.SetProp("PDB_ID", meta["pdb_id"])
        docked_rd.SetProp("PDB_SHA256", meta["pdb_sha256"])
        docked_rd.SetProp("RECEPTOR_POLAR_HD", str(meta["polar_hd_atoms"]))
        docked_rd.SetProp("COFACTORS_RETAINED", ",".join(meta["cofactors_retained"]) or "NONE")
        docked_rd.SetProp("BOX_CENTER_A", json.dumps(meta["box_center"]))
        docked_rd.SetProp("VINA_MEAN_KCAL_MOL", f"{vina_mean:.2f}")
        docked_rd.SetProp("VINA_STD_KCAL_MOL", f"{vina_std:.2f}")
        docked_rd.SetProp("VINA_SEEDS", json.dumps(seed_scores))
        docked_rd.SetProp("VINARDO_AFFINITY_KCAL_MOL", f"{vinardo_kcal:.2f}")
        docked_rd.SetProp("DECOY_VINA_MEAN", f"{db['vina_mean']:.2f}")
        docked_rd.SetProp("ENRICHMENT_VS_DECOYS", f"{enrichment_vina:+.2f}")
        docked_rd.SetProp("POSITIVE_CONTROL_PASSED", str(pc_passed))
        docked_rd.SetProp("GEOMETRIC_HBONDS", str(hbonds))
        docked_rd.SetProp("CLASHES_2_2A", str(clashes))
        docked_rd.SetProp("SA_SCORE", f"{sa_v:.2f}")
        docked_rd.SetProp("VALIDATION_TIER", tier)
        docked_rd.SetProp("VINA_VERSION", vina_pkg.__version__)
        docked_rd.SetProp("RDKIT_VERSION", rdkit_version)
        docked_rd.SetProp("LIGAND_HASH", lhash)

        sdf_path = os.path.join(OUT_DIR, f"{lhash}.sdf")
        w = Chem.SDWriter(sdf_path)
        w.write(docked_rd)
        w.close()

        rec = {
            "ligand_hash": lhash,
            "target_id": tid,
            "pdb_id": meta["pdb_id"],
            "pdb_sha256": meta["pdb_sha256"],
            "polar_hd_atoms": meta["polar_hd_atoms"],
            "cofactors_retained": meta["cofactors_retained"],
            "scaffold": scaf,
            "smiles": smi,
            "inchikey": ik,
            "molhash_kcal": float(row["affinity_kcal_mol"]),
            "vina_kcal": vina_mean,
            "vina_std": vina_std,
            "vina_seeds": seed_scores,
            "vinardo_kcal": vinardo_kcal,
            "decoy_vina_mean": db["vina_mean"],
            "enrichment_vina_kcal": enrichment_vina,
            "beats_decoys": beats_decoys,
            "positive_control_passed": pc_passed,
            "hbonds": hbonds,
            "clashes": clashes,
            "sa_score": sa_v,
            "sa_pass": sa_ok,
            "mw_da": mw,
            "logp": logp,
            "tpsa": tpsa,
            "qed": qed_v,
            "lipinski": lipinski,
            "veber": veber,
            "pains_clean": pains_ok,
            "brenk_clean": brenk_ok,
            "validation_tier": tier,
            "lab_certified": lab_pass,
            "sdf_url": f"/api/certified/{lhash}.sdf",
            "vina_version": vina_pkg.__version__,
            "rdkit_version": rdkit_version,
            "certified_at": int(time.time()),
        }
        certified.append(rec)
        print(
            f"  [{tid}/{meta['pdb_id']}] {scaf:<24} | Vina={vina_mean:>6.2f}+/-{vina_std:.2f} "
            f"(dDecoy={enrichment_vina:+.2f}) Vinardo={vinardo_kcal:>6.2f} | gHB={hbonds:<2} Cl={clashes} "
            f"SA={sa_v:.2f} | PC={'OK' if pc_passed else 'NO'} | {'PASS' if lab_pass else 'FILT'}"
        )

    certified.sort(key=lambda x: (not x["lab_certified"], x["enrichment_vina_kcal"], x["vina_kcal"]))
    idx_path = os.path.join(OUT_DIR, "index.json")
    open(idx_path, "w").write(json.dumps({
        "certifier_version": "3.0-strict",
        "vina_version": vina_pkg.__version__,
        "rdkit_version": rdkit_version,
        "updated_at": int(time.time()),
        "targets_covered": len(TARGETS),
        "positive_controls": positive_controls,
        "decoy_baselines": decoy_baselines,
        "count": len(certified),
        "lab_certified": sum(1 for x in certified if x.get("lab_certified")),
        "molecules": certified,
    }, indent=2))
    print(f"Wrote {len(certified)} certified molecules ({sum(1 for x in certified if x.get('lab_certified'))} strict COMPUTATIONALLY_VALIDATED) to {OUT_DIR}")


if __name__ == "__main__":
    certify_all()
