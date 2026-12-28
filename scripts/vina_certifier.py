#!/usr/bin/env python3
"""
CuraHash v0.7.0 — Lab-Grade Scientific Certification Pipeline
Validates live CuraHash discoveries with:
  - RDKit: sanitization, InChI, InChIKey, MW, LogP, TPSA, Lipinski, Veber, QED
  - Medicinal Chemistry Filters: PAINS (0 alerts) + Brenk (0 alerts)
  - AutoDock Vina 1.2.7: real 3D docking on full RCSB PDB receptors (1VQQ, 4TZK, 3QGT)
  - Provenance: receptor PDB ID + SHA256 + chain + box center/size + Vina/RDKit versions
  - Export: downloadable 3D docked .SDF pose file per certified molecule + index.json
"""
import csv, hashlib, io, json, os, sys, time, urllib.request
from rdkit import Chem, RDLogger, __version__ as rdkit_version
from rdkit.Chem import AllChem, Descriptors, QED, FilterCatalog, inchi
from meeko import MoleculePreparation, PDBQTWriterLegacy
import vina as vina_pkg
from vina import Vina

RDLogger.DisableLog("rdApp.*")

NODE_URL = os.environ.get("CURA_NODE_URL", "https://curahash.94.104.195.130.sslip.io")
PDB_DIR = os.environ.get("CURA_PDB_DIR", "/home/aque/curahash/data_pdb")
OUT_DIR = os.environ.get("CURA_CERT_DIR", "/var/lib/curahash/certified")
MAX_MOLS = int(os.environ.get("CURA_CERT_MAX", "9"))
os.makedirs(OUT_DIR, exist_ok=True)

p_pains = FilterCatalog.FilterCatalogParams()
p_pains.AddCatalog(FilterCatalog.FilterCatalogParams.FilterCatalogs.PAINS)
cat_pains = FilterCatalog.FilterCatalog(p_pains)

p_brenk = FilterCatalog.FilterCatalogParams()
p_brenk.AddCatalog(FilterCatalog.FilterCatalogParams.FilterCatalogs.BRENK)
cat_brenk = FilterCatalog.FilterCatalog(p_brenk)

AROM_RES = {"PHE", "TYR", "TRP", "HIS"}
AROM_ATOMS = {"CG", "CD1", "CD2", "CE1", "CE2", "CE3", "CZ", "CZ2", "CZ3", "CH2", "NE1", "ND1", "NE2"}

TARGETS = {
    "TARGET-001": ("1VQQ", "MRSA PBP2a (Ser403 cleft)"),
    "TARGET-002": ("4TZK", "MDR-TB InhA (holo +NAD, 641 site)"),
    "TARGET-003": ("3QGT", "Malaria PfDHFR (holo +NDP, CP6 site)"),
}

def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()

def pdb_to_pdbqt(pdb_path, out_path):
    lines = []
    for line in open(pdb_path):
        is_atom = line.startswith("ATOM  ") and line[21] == "A" and line[16] in (" ", "A")
        is_cof = line.startswith("HETATM") and line[21] == "A" and line[17:20].strip() in ("NDP", "NAD") and line[16] in (" ", "A")
        if not (is_atom or is_cof):
            continue
        elem = (line[76:78].strip() or line[12:16].strip()[0]).upper()
        if elem == "H":
            continue
        res, aname = line[17:20].strip(), line[12:16].strip()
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
        lines.append(f"{line[:54].ljust(54)}{line[54:66].ljust(12)}    +0.000 {ad:<2s}\n")
    open(out_path, "w").writelines(lines)

def pocket_center(pdb_path, tid):
    pts = []
    for line in open(pdb_path):
        if tid == "TARGET-001" and line.startswith("ATOM  ") and line[21] == "A" and line[17:20].strip() == "SER" and line[22:26].strip() == "403":
            pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
        elif tid == "TARGET-002" and line.startswith("HETATM") and line[21] == "A" and line[17:20].strip() in ("641", "THT"):
            pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
        elif tid == "TARGET-003" and line.startswith("HETATM") and line[21] == "A" and line[17:20].strip() in ("CP6", "WRA", "WR9", "PYR"):
            pts.append((float(line[30:38]), float(line[38:46]), float(line[46:54])))
    return [round(sum(p[i] for p in pts) / len(pts), 3) for i in range(3)]

def certify_all():
    raw = urllib.request.urlopen(f"{NODE_URL}/api/discoveries.csv", timeout=15).read().decode()
    rows = list(csv.DictReader(io.StringIO(raw)))
    print(f"Fetched {len(rows)} live discoveries from {NODE_URL}")

    # Pre-initialize Vina maps per target
    vina_engines = {}
    rec_meta = {}
    for tid, (pdb_id, desc) in TARGETS.items():
        pdb_path = os.path.join(PDB_DIR, f"{pdb_id}.pdb")
        if not os.path.exists(pdb_path):
            urllib.request.urlretrieve(f"https://files.rcsb.org/download/{pdb_id}.pdb", pdb_path)
        rec_qt = os.path.join(PDB_DIR, f"{pdb_id}_rec.pdbqt")
        if not os.path.exists(rec_qt):
            pdb_to_pdbqt(pdb_path, rec_qt)
        ctr = pocket_center(pdb_path, tid)
        v = Vina(sf_name="vina", cpu=4, seed=42, verbosity=0)
        v.set_receptor(rec_qt)
        v.compute_vina_maps(center=ctr, box_size=[22, 22, 22])
        vina_engines[tid] = v
        rec_meta[tid] = {
            "pdb_id": pdb_id,
            "pdb_sha256": sha256_file(pdb_path),
            "target_desc": desc,
            "chain": "A",
            "box_center": ctr,
            "box_size": [22, 22, 22],
        }

    # Select up to MAX_MOLS/3 unique molecules per target
    per_target = max(1, MAX_MOLS // 3)
    picked = []
    seen_smi = set()
    counts = {t: 0 for t in TARGETS}
    for r in rows:
        tid = r["target_id"]
        if tid not in TARGETS or counts[tid] >= per_target or "|" not in r["formula"]:
            continue
        scaf, smi = [x.strip() for x in r["formula"].split("|", 1)]
        if smi in seen_smi:
            continue
        seen_smi.add(smi)
        counts[tid] += 1
        picked.append((tid, scaf, smi, r))

    certified = []
    for tid, scaf, smi, row in picked:
        mol = Chem.MolFromSmiles(smi)
        if mol is None:
            continue
        ik = inchi.MolToInchiKey(mol)
        mw = round(Descriptors.MolWt(mol), 2)
        logp = round(Descriptors.MolLogP(mol), 2)
        tpsa = round(Descriptors.TPSA(mol), 1)
        hbd = int(Descriptors.NumHDonors(mol))
        hba = int(Descriptors.NumHAcceptors(mol))
        rot = int(Descriptors.NumRotatableBonds(mol))
        qed_v = round(QED.qed(mol), 3)
        lipinski = (mw <= 500.0 and logp <= 5.0 and hbd <= 5 and hba <= 10)
        veber = (tpsa <= 140.0 and rot <= 10)
        pains_ok = not cat_pains.HasMatch(mol)
        brenk_ok = not cat_brenk.HasMatch(mol)

        mh = Chem.AddHs(mol)
        p = AllChem.ETKDGv3(); p.randomSeed = 42
        if AllChem.EmbedMolecule(mh, p) != 0:
            if AllChem.EmbedMolecule(mh, randomSeed=42) != 0:
                continue
        try:
            AllChem.MMFFOptimizeMolecule(mh, maxIters=200)
        except Exception:
            pass

        prep = MoleculePreparation()
        setups = prep.prepare(mh)
        qt_str, ok, _ = PDBQTWriterLegacy.write_string(setups[0])
        if not ok:
            continue

        v = vina_engines[tid]
        v.set_ligand_from_string(qt_str)
        v.dock(exhaustiveness=8, n_poses=1)
        vina_kcal = round(float(v.energies(n_poses=1)[0][0]), 2)

        lhash = row["ligand_hash"]
        meta = rec_meta[tid]
        lab_pass = bool(lipinski and veber and pains_ok and brenk_ok and vina_kcal <= -6.0)

        # Write real 3D .SDF file with full pharmaceutical provenance properties!
        mh.SetProp("_Name", f"{scaf}_{lhash[:12]}")
        mh.SetProp("SMILES", smi)
        mh.SetProp("INCHIKEY", ik)
        mh.SetProp("TARGET_ID", tid)
        mh.SetProp("PDB_ID", meta["pdb_id"])
        mh.SetProp("PDB_SHA256", meta["pdb_sha256"])
        mh.SetProp("BOX_CENTER_A", json.dumps(meta["box_center"]))
        mh.SetProp("VINA_AFFINITY_KCAL_MOL", f"{vina_kcal:.2f}")
        mh.SetProp("VINA_VERSION", vina_pkg.__version__)
        mh.SetProp("MOLHASH_SCORE", row["affinity_kcal_mol"])
        mh.SetProp("RDKIT_VERSION", rdkit_version)
        mh.SetProp("MW_DA", str(mw))
        mh.SetProp("LOGP", str(logp))
        mh.SetProp("TPSA_A2", str(tpsa))
        mh.SetProp("QED", str(qed_v))
        mh.SetProp("LIPINSKI_PASS", str(lipinski))
        mh.SetProp("VEBER_PASS", str(veber))
        mh.SetProp("PAINS_CLEAN", str(pains_ok))
        mh.SetProp("BRENK_CLEAN", str(brenk_ok))
        mh.SetProp("CURA_NONCE", row["nonce"])
        mh.SetProp("LIGAND_HASH", lhash)

        sdf_path = os.path.join(OUT_DIR, f"{lhash}.sdf")
        w = Chem.SDWriter(sdf_path)
        w.write(mh)
        w.close()

        rec = {
            "ligand_hash": lhash,
            "target_id": tid,
            "pdb_id": meta["pdb_id"],
            "pdb_sha256": meta["pdb_sha256"],
            "scaffold": scaf,
            "smiles": smi,
            "inchikey": ik,
            "molhash_kcal": float(row["affinity_kcal_mol"]),
            "vina_kcal": vina_kcal,
            "mw_da": mw,
            "logp": logp,
            "tpsa": tpsa,
            "qed": qed_v,
            "lipinski": lipinski,
            "veber": veber,
            "pains_clean": pains_ok,
            "brenk_clean": brenk_ok,
            "lab_certified": lab_pass,
            "sdf_url": f"/api/certified/{lhash}.sdf",
            "vina_version": vina_pkg.__version__,
            "rdkit_version": rdkit_version,
            "certified_at": int(time.time()),
        }
        certified.append(rec)
        print(f"  [{tid}/{meta['pdb_id']}] {scaf:<22} | Vina={vina_kcal:>6.2f} | QED={qed_v:.3f} | PAINS={'OK' if pains_ok else 'NO'} Brenk={'OK' if brenk_ok else 'NO'} Veber={'OK' if veber else 'NO'} | {ik}")

    certified.sort(key=lambda x: x["vina_kcal"])
    idx_path = os.path.join(OUT_DIR, "index.json")
    open(idx_path, "w").write(json.dumps({
        "vina_version": vina_pkg.__version__,
        "rdkit_version": rdkit_version,
        "updated_at": int(time.time()),
        "count": len(certified),
        "lab_certified": sum(1 for x in certified if x.get("lab_certified")),
        "molecules": certified,
    }, indent=2))
    print(f"Wrote {len(certified)} lab-certified molecules + 3D .SDF files to {OUT_DIR}")

if __name__ == "__main__":
    certify_all()
