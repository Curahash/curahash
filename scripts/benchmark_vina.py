#!/usr/bin/env python3
"""
CuraHash — Independent AutoDock Vina 1.2.7 + RDKit Scientific Benchmark
Compares live CuraHash MolHash-V1 discoveries against:
  1. Clinical reference inhibitors (positive controls)
  2. Small-molecule negative controls (decoys)
on the 3 real RCSB PDB protein targets:
  - TARGET-001: 1VQQ (MRSA PBP2a, Ser403 active cleft)
  - TARGET-002: 4TZK (MDR-TB InhA, co-crystallized NAD binding site)
  - TARGET-003: 3QGT (Malaria PfDHFR, co-crystallized NDP active site)
"""
import csv, io, os, sys, math, urllib.request
from rdkit import Chem, RDLogger
from rdkit.Chem import AllChem, Descriptors, QED, FilterCatalog
from meeko import MoleculePreparation, PDBQTWriterLegacy
from vina import Vina

RDLogger.DisableLog("rdApp.*")

# PAINS medicinal chemistry filter
pains_params = FilterCatalog.FilterCatalogParams()
pains_params.AddCatalog(FilterCatalog.FilterCatalogParams.FilterCatalogs.PAINS)
pains_catalog = FilterCatalog.FilterCatalog(pains_params)

AROM_RES = {"PHE", "TYR", "TRP", "HIS"}
AROM_ATOMS = {"CG", "CD1", "CD2", "CE1", "CE2", "CE3", "CZ", "CZ2", "CZ3", "CH2", "NE1", "ND1", "NE2"}

def pdb_to_receptor_pdbqt(pdb_path, out_path, chain="A"):
    lines = []
    for line in open(pdb_path):
        if not line.startswith("ATOM  "):
            continue
        ch = line[21]
        if chain and ch != chain:
            continue
        alt = line[16]
        if alt not in (" ", "A"):
            continue
        elem = line[76:78].strip().upper()
        if not elem:
            elem = line[12:16].strip()[0].upper()
        if elem == "H":
            continue
        res = line[17:20].strip()
        aname = line[12:16].strip()
        if elem == "C":
            ad = "A" if (res in AROM_RES and aname in AROM_ATOMS) else "C"
        elif elem == "N":
            ad = "NA" if (res == "HIS" and aname in ("ND1", "NE2")) else "N"
        elif elem == "O":
            ad = "OA"
        elif elem == "S":
            ad = "SA"
        else:
            ad = elem
        base = line[:54].ljust(54)
        occ_b = line[54:66].ljust(12)
        lines.append(f"{base}{occ_b}    +0.000 {ad:<2s}\n")
    open(out_path, "w").writelines(lines)
    return len(lines)

def find_pocket_center(pdb_path, target_id):
    pts = []
    for line in open(pdb_path):
        if target_id == "TARGET-001":
            # 1VQQ chain A Ser403 active cleft
            if line.startswith("ATOM  ") and line[21] == "A" and line[17:20].strip() == "SER" and line[22:26].strip() == "403":
                pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
        elif target_id == "TARGET-002":
            # 4TZK co-crystallized NAD/THT ligand in chain A
            if line.startswith("HETATM") and line[21] == "A" and line[17:20].strip() in ("NAD", "THT"):
                pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
        elif target_id == "TARGET-003":
            # 3QGT co-crystallized NDP/WR9 ligand in chain A
            if line.startswith("HETATM") and line[21] == "A" and line[17:20].strip() in ("NDP", "WRA", "WR9", "PYR"):
                pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
    assert pts, f"No anchor atoms found for {target_id}"
    cx = sum(p[0] for p in pts) / len(pts)
    cy = sum(p[1] for p in pts) / len(pts)
    cz = sum(p[2] for p in pts) / len(pts)
    return [round(cx, 3), round(cy, 3), round(cz, 3)]

def smiles_to_pdbqt(smi):
    mol = Chem.MolFromSmiles(smi)
    if mol is None:
        return None, None
    qed_val = round(QED.qed(mol), 3)
    mw = round(Descriptors.MolWt(mol), 1)
    logp = round(Descriptors.MolLogP(mol), 2)
    pains = pains_catalog.HasMatch(mol)
    mh = Chem.AddHs(mol)
    params = AllChem.ETKDGv3()
    params.randomSeed = 42
    if AllChem.EmbedMolecule(mh, params) != 0:
        if AllChem.EmbedMolecule(mh, randomSeed=42) != 0:
            return None, {"qed": qed_val, "mw": mw, "logp": logp, "pains": pains}
    try:
        AllChem.MMFFOptimizeMolecule(mh, maxIters=200)
    except Exception:
        pass
    prep = MoleculePreparation()
    setups = prep.prepare(mh)
    pdbqt_str, is_ok, err = PDBQTWriterLegacy.write_string(setups[0])
    if not is_ok:
        return None, {"qed": qed_val, "mw": mw, "logp": logp, "pains": pains}
    return pdbqt_str, {"qed": qed_val, "mw": mw, "logp": logp, "pains": pains}

# Fetch live discoveries from CuraHash Testnet v0.5.0
url = "https://curahash.94.104.195.130.sslip.io/api/discoveries.csv"
raw_csv = urllib.request.urlopen(url, timeout=15).read().decode()
rows = list(csv.DictReader(io.StringIO(raw_csv)))
print(f"Loaded {len(rows)} live CuraHash v0.5.0 discoveries from Testnet")

TARGETS = {
    "TARGET-001": {
        "pdb": "/tmp/vina_bench/1VQQ.pdb",
        "name": "MRSA PBP2a (1VQQ)",
        "controls": [
            ("REF: Methicillin (beta-lactam)", "COc1cccc(OC)c1C(=O)N[C@@H]1C(=O)N2[C@@H](C(=O)O)C(C)(C)S[C@H]12"),
            ("REF: Oxacillin (beta-lactam)",   "Cc1onc(-c2ccccc2)c1C(=O)N[C@@H]1C(=O)N2[C@@H](C(=O)O)C(C)(C)S[C@H]12"),
            ("DECOY: Urea",                    "NC(=O)N"),
            ("DECOY: Acetone",                 "CC(=O)C"),
        ],
    },
    "TARGET-002": {
        "pdb": "/tmp/vina_bench/4TZK.pdb",
        "name": "MDR-TB InhA (4TZK)",
        "controls": [
            ("REF: Triclosan (InhA inhibitor)", "Oc1cc(Cl)ccc1Oc1ccc(Cl)cc1Cl"),
            ("REF: Isoniazid (TB first-line)",  "NNC(=O)c1ccncc1"),
            ("DECOY: Urea",                     "NC(=O)N"),
            ("DECOY: Acetone",                  "CC(=O)C"),
        ],
    },
    "TARGET-003": {
        "pdb": "/tmp/vina_bench/3QGT.pdb",
        "name": "Malaria PfDHFR (3QGT)",
        "controls": [
            ("REF: Pyrimethamine (PfDHFR)",     "CCc1nc(N)nc(N)c1-c1ccc(Cl)cc1"),
            ("REF: Cycloguanil (PfDHFR)",       "CC1(C)N=C(N)N=C(N)N1c1ccc(Cl)cc1"),
            ("DECOY: Urea",                     "NC(=O)N"),
            ("DECOY: Acetone",                  "CC(=O)C"),
        ],
    },
}

all_cura_vina = []
all_ref_vina = []
all_decoy_vina = []
all_pains_pass = 0
all_cura_total = 0

for tid, cfg in TARGETS.items():
    rec_qt = f"/tmp/vina_bench/{tid}_rec.pdbqt"
    n_atoms = pdb_to_receptor_pdbqt(cfg["pdb"], rec_qt, chain="A")
    center = find_pocket_center(cfg["pdb"], tid)
    print(f"\n=== {tid}: {cfg['name']} | receptor atoms={n_atoms} | center={center} ===")

    v = Vina(sf_name="vina", cpu=4, seed=42, verbosity=0)
    v.set_receptor(rec_qt)
    v.compute_vina_maps(center=center, box_size=[22, 22, 22])

    # Pick top 5 unique CuraHash discoveries for this target
    seen = set()
    t_rows = []
    for r in rows:
        if r["target_id"] == tid and "|" in r["formula"]:
            scaf, smi = [x.strip() for x in r["formula"].split("|", 1)]
            if smi not in seen:
                seen.add(smi)
                t_rows.append((scaf, smi, float(r["affinity_kcal_mol"])))
        if len(t_rows) >= 5:
            break

    print(f"{'Label':<34} | {'MolHash':>8} | {'Vina(kcal)':>10} | {'QED':>5} | {'PAINS':>5} | SMILES")
    print("-" * 115)

    for scaf, smi, mh_score in t_rows:
        qt, desc = smiles_to_pdbqt(smi)
        if not qt:
            print(f"{'CURA: ' + scaf:<34} | {mh_score:>8.3f} | {'FAIL':>10} | {desc['qed']:>5} | {'Y' if desc['pains'] else 'OK':>5} | {smi}")
            continue
        v.set_ligand_from_string(qt)
        v.dock(exhaustiveness=8, n_poses=3)
        vina_score = round(float(v.energies(n_poses=1)[0][0]), 2)
        all_cura_vina.append(vina_score)
        all_cura_total += 1
        if not desc["pains"]:
            all_pains_pass += 1
        print(f"{'CURA: ' + scaf:<34} | {mh_score:>8.3f} | {vina_score:>10.2f} | {desc['qed']:>5.3f} | {'PAINS' if desc['pains'] else 'OK':>5} | {smi}")

    for label, smi in cfg["controls"]:
        qt, desc = smiles_to_pdbqt(smi)
        v.set_ligand_from_string(qt)
        v.dock(exhaustiveness=8, n_poses=3)
        vina_score = round(float(v.energies(n_poses=1)[0][0]), 2)
        if label.startswith("REF:"):
            all_ref_vina.append(vina_score)
        else:
            all_decoy_vina.append(vina_score)
        print(f"{label:<34} | {'--':>8} | {vina_score:>10.2f} | {desc['qed']:>5.3f} | {'PAINS' if desc['pains'] else 'OK':>5} | {smi}")

print("\n=== SUMMARY (AutoDock Vina 1.2.7, exhaustiveness=8, real RCSB PDB pockets) ===")
if all_cura_vina:
    print(f"CuraHash v0.5.0 candidates (n={len(all_cura_vina)}): mean Vina = {sum(all_cura_vina)/len(all_cura_vina):.2f} kcal/mol | best = {min(all_cura_vina):.2f} kcal/mol | PAINS-clean = {all_pains_pass}/{all_cura_total}")
if all_ref_vina:
    print(f"Clinical Reference Drugs   (n={len(all_ref_vina)}): mean Vina = {sum(all_ref_vina)/len(all_ref_vina):.2f} kcal/mol | best = {min(all_ref_vina):.2f} kcal/mol")
if all_decoy_vina:
    print(f"Small-Molecule Decoys      (n={len(all_decoy_vina)}): mean Vina = {sum(all_decoy_vina)/len(all_decoy_vina):.2f} kcal/mol | best = {min(all_decoy_vina):.2f} kcal/mol")
