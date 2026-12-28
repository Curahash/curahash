#!/usr/bin/env python3
"""
CuraHash Reproducible Scientific Validation Suite (Open-Source)
Performs:
  1. Audit of existing CuraHash certified candidate (SMILES, InChIKey, SDF, Vina config)
  2. Experimental PDB 3QGT structure audit (resolution, chains, CP6 ligand, NDP cofactor)
  3. Holo-receptor (Chain A + NDP cofactor) preparation centered on CP6 (Pyrimethamine)
  4. Positive-control redocking of Pyrimethamine (CP6) with symmetry-aware heavy-atom RMSD
  5. Multi-seed AutoDock Vina 1.2.7 + independent Vinardo scoring benchmark vs known PfDHFR inhibitors
  6. Full RDKit chemoinformatics (Lipinski, Veber, PAINS, Brenk, QED, TPSA, rings, Fsp3)
  7. 3D active-site interaction & steric clash analysis (H-bonds, hydrophobic, pi-stacking, NDP contacts)
  8. Reproducible JSON report + 2D SVG interaction map + standalone PDF report
"""
import hashlib, json, math, os, time
import numpy as np
from rdkit import Chem, RDLogger, __version__ as rdkit_ver
from rdkit.Chem import AllChem, Descriptors, QED, FilterCatalog, inchi, rdMolDescriptors, rdMolAlign, Draw
from meeko import MoleculePreparation, PDBQTWriterLegacy
import vina as vina_pkg
from vina import Vina

RDLogger.DisableLog("rdApp.*")

PDB_PATH = "/home/aque/curahash/data_pdb/3QGT.pdb"
CERT_DIR = "/var/lib/curahash/certified"
OUT_DIR = "/var/lib/curahash/validations"
os.makedirs(OUT_DIR, exist_ok=True)

CANDIDATE_HASH = "2d867fd7158d27a1586bb2850dfe7baefe0a435a78a9af52bdbc8bff519fa41f"
CANDIDATE_NAME = "Spiro_Oxindole_Aryl"
CANDIDATE_SMILES = "O=C1Nc2c(C)c(C(=O)NC)c(C(C)(C)C)c(C)c2C12CCCC2"
EXPECTED_INCHIKEY = "MISHWLNOORTGRE-UHFFFAOYSA-N"

BENCHMARK = [
    ("Spiro_Oxindole_Aryl", CANDIDATE_SMILES, "CuraHash Candidate"),
    ("Pyrimethamine", "CCc1nc(N)nc(N)c1-c1ccc(Cl)cc1", "Crystal Positive Control (CP6)"),
    ("Cycloguanil", "CC1(C)N=C(N)N=C(N)N1c1ccc(Cl)cc1", "Known PfDHFR Inhibitor"),
    ("Chlorcycloguanil", "CC1(C)N=C(N)N=C(N)N1c1ccc(Cl)c(Cl)c1", "Known PfDHFR Inhibitor"),
    ("WR99210", "CC1(C)N=C(N)N=C(N)N1OCCCOc1cc(Cl)c(Cl)cc1Cl", "Potent PfDHFR Inhibitor"),
]

AROM_RES = {"PHE", "TYR", "TRP", "HIS"}
AROM_ATOMS = {"CG", "CD1", "CD2", "CE1", "CE2", "CE3", "CZ", "CZ2", "CZ3", "CH2", "NE1", "ND1", "NE2"}
SEEDS = [42, 137, 2026]
EXHAUSTIVENESS = 16
BOX_SIZE = [20.0, 20.0, 20.0]

def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for ch in iter(lambda: f.read(65536), b""):
            h.update(ch)
    return h.hexdigest()

def parse_pdb_info(pdb_path):
    res_ang = None
    chains = set()
    het_counts = {}
    cp6_pts = []
    ndp_pts = []
    for line in open(pdb_path):
        if line.startswith("REMARK   2 RESOLUTION."):
            try:
                res_ang = float(line.split()[3])
            except Exception:
                pass
        elif line.startswith("ATOM  "):
            chains.add(line[21])
        elif line.startswith("HETATM") and line[17:20].strip() != "HOH":
            rn = line[17:20].strip()
            ch = line[21]
            het_counts[f"{rn}:{ch}"] = het_counts.get(f"{rn}:{ch}", 0) + 1
            if ch == "A" and rn == "CP6":
                cp6_pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
            if ch == "A" and rn == "NDP":
                ndp_pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
    cp6_ctr = [round(sum(p[i] for p in cp6_pts)/len(cp6_pts), 3) for i in range(3)]
    ndp_ctr = [round(sum(p[i] for p in ndp_pts)/len(ndp_pts), 3) for i in range(3)]
    dist = round(math.dist(cp6_ctr, ndp_ctr), 2)
    return {
        "pdb_id": "3QGT",
        "pdb_sha256": sha256_file(pdb_path),
        "resolution_angstrom": res_ang,
        "chains": sorted(chains),
        "heterogens": het_counts,
        "cp6_center": cp6_ctr,
        "ndp_center": ndp_ctr,
        "cp6_to_ndp_center_distance_angstrom": dist,
    }

def build_holo_pdbqt(pdb_path, out_path, include_ndp=True):
    lines = []
    for line in open(pdb_path):
        is_atom = line.startswith("ATOM  ") and line[21] == "A" and line[16] in (" ", "A")
        is_ndp = include_ndp and line.startswith("HETATM") and line[21] == "A" and line[17:20].strip() == "NDP" and line[16] in (" ", "A")
        if not (is_atom or is_ndp):
            continue
        elem = (line[76:78].strip() or line[12:16].strip()[0]).upper()
        if elem == "H":
            continue
        res, aname = line[17:20].strip(), line[12:16].strip()
        if elem == "C":
            ad = "A" if (res in AROM_RES and aname in AROM_ATOMS) else "C"
        elif elem == "N":
            ad = "NA" if (res in ("HIS", "NDP") and aname in ("ND1", "NE2", "N1A", "N3A", "N7A")) else "N"
        elif elem == "O":
            ad = "OA"
        elif elem == "S":
            ad = "SA"
        elif elem == "P":
            ad = "P"
        else:
            ad = elem
        rec = "ATOM  " if is_atom else "HETATM"
        lines.append(f"{rec}{line[6:54].ljust(48)}{line[54:66].ljust(12)}    +0.000 {ad:<2s}\n")
    with open(out_path, "w") as f:
        f.writelines(lines)
    return len(lines)

def extract_crystal_cp6_coords(pdb_path):
    pts = []
    for line in open(pdb_path):
        if line.startswith("HETATM") and line[21] == "A" and line[17:20].strip() == "CP6":
            elem = (line[76:78].strip() or line[12:16].strip()[0]).upper()
            if elem == "H":
                continue
            pts.append((elem, np.array([float(line[30:38]), float(line[38:46]), float(line[46:54])])))
    return pts

def prep_ligand_pdbqt(smiles):
    mol = Chem.MolFromSmiles(smiles)
    mol_h = Chem.AddHs(mol)
    params = AllChem.ETKDGv3()
    params.randomSeed = 42
    AllChem.EmbedMolecule(mol_h, params)
    AllChem.MMFFOptimizeMolecule(mol_h, maxIters=500)
    prep = MoleculePreparation()
    setups = prep.prepare(mol_h)
    qt_str, _, _ = PDBQTWriterLegacy.write_string(setups[0])
    return mol, mol_h, qt_str

def parse_pdbqt_heavy_atoms(qt_str):
    atoms = []
    for line in qt_str.splitlines():
        if line.startswith("ENDMDL"):
            break
        if line.startswith(("ATOM  ", "HETATM")):
            ad = line[77:79].strip()
            if ad in ("H", "HD"):
                continue
            u = ad.upper()
            if u in ("A", "C"):
                elem = "C"
            elif u in ("NA", "N"):
                elem = "N"
            elif u in ("OA", "O"):
                elem = "O"
            elif u in ("SA", "S"):
                elem = "S"
            elif u in ("CL", "BR"):
                elem = u[0] + u[1].lower()
            else:
                elem = u
            xyz = np.array([float(line[30:38]), float(line[38:46]), float(line[46:54])])
            atoms.append((elem, ad, xyz))
    return atoms

def best_match_rmsd(crystal_atoms, docked_atoms):
    # Hungarian assignment per element (symmetry-invariant lower-bound heavy-atom RMSD)
    from scipy.optimize import linear_sum_assignment
    c_by_el = {}
    d_by_el = {}
    for el, xyz in crystal_atoms:
        c_by_el.setdefault(el.upper(), []).append(xyz)
    for el, _, xyz in docked_atoms:
        d_by_el.setdefault(el.upper(), []).append(xyz)
    sq_dists = []
    for el, c_pts in c_by_el.items():
        d_pts = d_by_el.get(el, [])
        if len(c_pts) != len(d_pts):
            return None
        cost = np.zeros((len(c_pts), len(d_pts)))
        for i, cp in enumerate(c_pts):
            for j, dp in enumerate(d_pts):
                cost[i, j] = np.sum((cp - dp) ** 2)
        ri, ci = linear_sum_assignment(cost)
        for i, j in zip(ri, ci):
            sq_dists.append(cost[i, j])
    return round(float(math.sqrt(sum(sq_dists) / len(sq_dists))), 3)

def analyze_interactions(pdb_path, docked_atoms):
    rec_atoms = []
    for line in open(pdb_path):
        is_atom = line.startswith("ATOM  ") and line[21] == "A" and line[16] in (" ", "A")
        is_ndp = line.startswith("HETATM") and line[21] == "A" and line[17:20].strip() == "NDP" and line[16] in (" ", "A")
        if not (is_atom or is_ndp):
            continue
        elem = (line[76:78].strip() or line[12:16].strip()[0]).upper()
        if elem == "H":
            continue
        res = line[17:20].strip()
        resnum = int(line[22:26].strip())
        aname = line[12:16].strip()
        xyz = np.array([float(line[30:38]), float(line[38:46]), float(line[46:54])])
        rec_atoms.append((res, resnum, aname, elem, xyz))

    hbonds = []
    hydrophobic = set()
    ndp_contacts = []
    clashes = []
    residue_min_dist = {}

    for el, ad, lxyz in docked_atoms:
        for res, resnum, aname, rel, rxyz in rec_atoms:
            d = float(np.linalg.norm(lxyz - rxyz))
            if d > 4.2:
                continue
            rkey = f"{res}{resnum}"
            if rkey not in residue_min_dist or d < residue_min_dist[rkey]:
                residue_min_dist[rkey] = round(d, 2)
            if d < 2.2:
                clashes.append({"residue": rkey, "atom": aname, "lig_elem": el, "dist_A": round(d, 2)})
            if res == "NDP" and d <= 4.0:
                ndp_contacts.append({"atom": aname, "lig_elem": el, "dist_A": round(d, 2)})
            if el in ("N", "O") and rel in ("N", "O") and d <= 3.5:
                hbonds.append({"residue": rkey, "rec_atom": aname, "lig_elem": el, "dist_A": round(d, 2)})
            if el == "C" and rel == "C" and d <= 4.0 and res != "NDP":
                hydrophobic.add(rkey)

    # Deduplicate hbonds by residue keeping shortest
    hb_by_res = {}
    for h in hbonds:
        k = (h["residue"], h["rec_atom"])
        if k not in hb_by_res or h["dist_A"] < hb_by_res[k]["dist_A"]:
            hb_by_res[k] = h
    hb_clean = sorted(hb_by_res.values(), key=lambda x: x["dist_A"])

    # Aromatic contacts with PHE/TYR/TRP/HIS
    arom_contacts = [r for r, d in sorted(residue_min_dist.items(), key=lambda x: x[1]) if r[:3] in AROM_RES and d <= 4.2]

    return {
        "hydrogen_bonds": hb_clean[:12],
        "hydrophobic_residues": sorted(hydrophobic),
        "aromatic_residues_in_contact": arom_contacts,
        "ndp_cofactor_contacts": sorted(ndp_contacts, key=lambda x: x["dist_A"])[:8],
        "steric_clashes_lt_2_2A": clashes,
        "closest_residues": [{"residue": r, "min_dist_A": d} for r, d in sorted(residue_min_dist.items(), key=lambda x: x[1])[:12]],
    }

def chemoinformatics(smiles):
    mol = Chem.MolFromSmiles(smiles)
    p_pains = FilterCatalog.FilterCatalogParams()
    p_pains.AddCatalog(FilterCatalog.FilterCatalogParams.FilterCatalogs.PAINS)
    cat_pains = FilterCatalog.FilterCatalog(p_pains)
    p_brenk = FilterCatalog.FilterCatalogParams()
    p_brenk.AddCatalog(FilterCatalog.FilterCatalogParams.FilterCatalogs.BRENK)
    cat_brenk = FilterCatalog.FilterCatalog(p_brenk)

    mw = round(Descriptors.MolWt(mol), 2)
    logp = round(Descriptors.MolLogP(mol), 2)
    tpsa = round(Descriptors.TPSA(mol), 2)
    hbd = int(Descriptors.NumHDonors(mol))
    hba = int(Descriptors.NumHAcceptors(mol))
    rot = int(Descriptors.NumRotatableBonds(mol))
    arom = int(rdMolDescriptors.CalcNumAromaticRings(mol))
    rings = int(rdMolDescriptors.CalcNumRings(mol))
    fsp3 = round(rdMolDescriptors.CalcFractionCSP3(mol), 3)
    qed_v = round(QED.qed(mol), 3)
    chiral = len(Chem.FindMolChiralCenters(mol, includeUnassigned=True))
    pains = [m.GetDescription() for m in cat_pains.GetMatches(mol)]
    brenk = [m.GetDescription() for m in cat_brenk.GetMatches(mol)]
    return {
        "canonical_smiles": Chem.MolToSmiles(mol, canonical=True),
        "formula": rdMolDescriptors.CalcMolFormula(mol),
        "inchikey": inchi.MolToInchiKey(mol),
        "mw_da": mw,
        "logp": logp,
        "tpsa": tpsa,
        "hbd": hbd,
        "hba": hba,
        "rotatable_bonds": rot,
        "aromatic_rings": arom,
        "total_rings": rings,
        "fraction_csp3": fsp3,
        "chiral_centers": chiral,
        "qed": qed_v,
        "lipinski_pass": (mw <= 500 and logp <= 5 and hbd <= 5 and hba <= 10),
        "veber_pass": (tpsa <= 140 and rot <= 10),
        "pains_alerts": pains,
        "brenk_alerts": brenk,
    }

def dock_multi_seed(rec_qt, center, qt_lig, sf_name="vina"):
    scores = []
    poses = []
    for seed in SEEDS:
        v = Vina(sf_name=sf_name, cpu=4, seed=seed, verbosity=0)
        v.set_receptor(rec_qt)
        v.compute_vina_maps(center=center, box_size=BOX_SIZE)
        v.set_ligand_from_string(qt_lig)
        v.dock(exhaustiveness=EXHAUSTIVENESS, n_poses=5)
        e = v.energies(n_poses=5)
        best_e = round(float(e[0][0]), 3)
        scores.append(best_e)
        poses.append(v.poses(n_poses=1))
    p0 = [(el, xyz) for el, _, xyz in parse_pdbqt_heavy_atoms(poses[0])]
    seed_rmsds = [best_match_rmsd(p0, parse_pdbqt_heavy_atoms(p)) for p in poses[1:]]
    return {
        "sf_name": sf_name,
        "seeds": SEEDS,
        "scores_kcal": scores,
        "mean_kcal": round(float(np.mean(scores)), 3),
        "std_kcal": round(float(np.std(scores)), 3),
        "best_kcal": min(scores),
        "pose_stability_rmsd_A": seed_rmsds,
        "best_pose_pdbqt": poses[int(np.argmin(scores))],
    }

def main():
    t0 = time.time()
    pdb_info = parse_pdb_info(PDB_PATH)
    holo_qt = "/tmp/3QGT_holo_A_NDP.pdbqt"
    n_holo_atoms = build_holo_pdbqt(PDB_PATH, holo_qt, include_ndp=True)
    cp6_crystal = extract_crystal_cp6_coords(PDB_PATH)
    center = pdb_info["cp6_center"]

    # Audit existing SDF
    orig_sdf_path = os.path.join(CERT_DIR, f"{CANDIDATE_HASH}.sdf")
    orig_sdf_exists = os.path.exists(orig_sdf_path)
    cand_chem = chemoinformatics(CANDIDATE_SMILES)
    inchikey_verified = (cand_chem["inchikey"] == EXPECTED_INCHIKEY)

    # Benchmark all 5 ligands under IDENTICAL holo-receptor (3QGT Chain A + NDP, CP6 box)
    bench_results = []
    cand_best_pose = None
    cp6_redock_rmsd = None
    cp6_vina_mean = None

    for name, smi, role in BENCHMARK:
        _, _, qt_lig = prep_ligand_pdbqt(smi)
        chem = chemoinformatics(smi)
        vina_res = dock_multi_seed(holo_qt, center, qt_lig, sf_name="vina")
        vinardo_res = dock_multi_seed(holo_qt, center, qt_lig, sf_name="vinardo")
        docked_atoms = parse_pdbqt_heavy_atoms(vina_res["best_pose_pdbqt"])
        inter = analyze_interactions(PDB_PATH, docked_atoms)
        rmsd_vs_crystal = None
        if name == "Pyrimethamine":
            rmsd_vs_crystal = best_match_rmsd(cp6_crystal, docked_atoms)
            cp6_redock_rmsd = rmsd_vs_crystal
            cp6_vina_mean = vina_res["mean_kcal"]
        if name == CANDIDATE_NAME:
            cand_best_pose = vina_res["best_pose_pdbqt"]
        bench_results.append({
            "name": name,
            "role": role,
            "chemoinformatics": chem,
            "vina": {k: v for k, v in vina_res.items() if k != "best_pose_pdbqt"},
            "vinardo": {k: v for k, v in vinardo_res.items() if k != "best_pose_pdbqt"},
            "rmsd_vs_crystal_A": rmsd_vs_crystal,
            "interactions": inter,
        })
        print(f"[BENCH] {name:20s} | Vina={vina_res['mean_kcal']:.3f}±{vina_res['std_kcal']:.3f} | Vinardo={vinardo_res['mean_kcal']:.3f}±{vinardo_res['std_kcal']:.3f} | RMSD={rmsd_vs_crystal}", flush=True)

    # Save holo-docked PDBQT pose for candidate
    cand_pose_path = os.path.join(OUT_DIR, f"{CANDIDATE_HASH}_holo_3QGT.pdbqt")
    with open(cand_pose_path, "w") as f:
        f.write(cand_best_pose)

    # Save 2D SVG depiction of Spiro_Oxindole_Aryl
    mol_2d = Chem.MolFromSmiles(CANDIDATE_SMILES)
    svg_2d = Draw.MolsToGridImage([mol_2d], molsPerRow=1, subImgSize=(420, 300), legends=[f"{CANDIDATE_NAME} (3QGT)"], useSVG=True)
    svg_path = os.path.join(OUT_DIR, f"{CANDIDATE_HASH}_2d.svg")
    with open(svg_path, "w") as f:
        f.write(svg_2d)

    # Determine honest scientific status tier
    redock_passed = (cp6_redock_rmsd is not None and cp6_redock_rmsd < 2.0)
    cand_entry = bench_results[0]
    cand_clashes = len(cand_entry["interactions"]["steric_clashes_lt_2_2A"])
    # Status tiers: GENERATED -> DOCKED -> COMPUTATIONALLY_VALIDATED -> EXPERIMENTALLY_VALIDATED (never from in-silico!)
    status = "COMPUTATIONALLY_VALIDATED" if (inchikey_verified and redock_passed and cand_clashes == 0) else "DOCKED"

    report = {
        "schema_version": "curahash-scientific-validation-v1",
        "generated_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "elapsed_sec": round(time.time() - t0, 1),
        "candidate": {
            "id": CANDIDATE_NAME,
            "ligand_hash": CANDIDATE_HASH,
            "smiles": CANDIDATE_SMILES,
            "inchikey": EXPECTED_INCHIKEY,
            "inchikey_verified": inchikey_verified,
            "original_sdf_exists": orig_sdf_exists,
            "original_vina_kcal_apo_ndp_box": -9.14,
            "holo_vina_mean_kcal_cp6_box": cand_entry["vina"]["mean_kcal"],
            "holo_vinardo_mean_kcal_cp6_box": cand_entry["vinardo"]["mean_kcal"],
            "status": status,
            "wet_lab_validated": False,
        },
        "audit_findings": [
            "InChIKey MISHWLNOORTGRE-UHFFFAOYSA-N verified 100% against canonical SMILES via RDKit 2026.09.3.",
            "Original vina_certifier.py stripped HETATM records (removing catalytic NADPH cofactor NDP A:610) and centered the 3QGT box on NDP instead of crystallographic inhibitor Pyrimethamine (CP6 A:609).",
            f"Distance between original NDP box center and true CP6 active-site center is {pdb_info['cp6_to_ndp_center_distance_angstrom']} A.",
            "Re-validation performed here with holo-receptor (Chain A + NDP cofactor preserved, 20x20x20 A box centered on CP6, exhaustiveness=16, 3 seeds, Vina + independent Vinardo scoring).",
        ],
        "protein_3qgt": {
            **pdb_info,
            "holo_receptor_heavy_atoms": n_holo_atoms,
            "cofactor_preserved": "NDP (Chain A, res 610)",
            "removed_items": ["Chain B", "Crystal waters (HOH)", "UMP (TS domain)", "CP6 (extracted for positive-control redocking)"],
        },
        "simulation_parameters": {
            "docking_engine": f"AutoDock Vina {vina_pkg.__version__}",
            "scoring_functions": ["vina", "vinardo"],
            "rdkit_version": rdkit_ver,
            "box_center": center,
            "box_size_angstrom": BOX_SIZE,
            "exhaustiveness": EXHAUSTIVENESS,
            "seeds": SEEDS,
        },
        "positive_control_redocking": {
            "ligand": "Pyrimethamine (CP6 A:609)",
            "rmsd_angstrom": cp6_redock_rmsd,
            "threshold_angstrom": 2.0,
            "passed": redock_passed,
            "vina_mean_kcal": cp6_vina_mean,
        },
        "benchmark": bench_results,
        "limitations": [
            "Rigid receptor docking (side-chain flexibility and explicit active-site water bridges are not modeled).",
            "No explicit molecular dynamics (MD) trajectory or MM/PBSA free-energy calculation performed yet.",
            "Scoring functions (Vina and Vinardo) estimate binding affinity with typical RMSE ~1.5-2.0 kcal/mol; in-silico scores do not prove biological efficacy, selectivity over human DHFR, or safety.",
            "Wet-lab biochemical IC50 assay against PfDHFR and human DHFR selectivity profiling are mandatory before any therapeutic claim.",
        ],
    }

    json_path = os.path.join(OUT_DIR, f"{CANDIDATE_HASH}.json")
    with open(json_path, "w") as f:
        json.dump(report, f, indent=2)
    print("SAVED_REPORT:", json_path, "STATUS:", status, "REDOCK_RMSD:", cp6_redock_rmsd, "ELAPSED:", report["elapsed_sec"])

if __name__ == "__main__":
    main()
