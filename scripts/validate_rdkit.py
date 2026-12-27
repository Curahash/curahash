#!/usr/bin/env python3
"""Independent RDKit chemical validation for CuraHash (CURA) MolHash-V1 discoveries."""
import json, sys, urllib.request
from rdkit import Chem, RDLogger
from rdkit.Chem import Descriptors, QED, AllChem, rdMolDescriptors

RDLogger.DisableLog("rdApp.*")
url = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8352/api/discoveries"
data = json.loads(urllib.request.urlopen(url, timeout=10).read().decode())["discoveries"]

ok_san = ok_lip = ok_3d = 0
qeds = []
for d in data:
    _, smi = [x.strip() for x in d["formula"].split("|", 1)]
    mol = Chem.MolFromSmiles(smi)
    if mol is None:
        continue
    ok_san += 1
    mw = Descriptors.MolWt(mol)
    logp = Descriptors.MolLogP(mol)
    hbd = rdMolDescriptors.CalcNumHBD(mol)
    hba = rdMolDescriptors.CalcNumHBA(mol)
    if mw <= 500 and logp <= 5.0 and hbd <= 5 and hba <= 10:
        ok_lip += 1
    qeds.append(QED.qed(mol))
    m3 = Chem.AddHs(mol)
    if AllChem.EmbedMolecule(m3, AllChem.ETKDGv3()) == 0:
        ok_3d += 1

n = max(1, len(data))
print(f"Discoveries audited     : {len(data)}")
print(f"RDKit Valid & Sanitized : {ok_san}/{len(data)} ({100*ok_san/n:.1f}%)")
print(f"Lipinski Rule-of-5 PASS : {ok_lip}/{len(data)} ({100*ok_lip/n:.1f}%)")
print(f"3D ETKDGv3 Conformer OK : {ok_3d}/{len(data)} ({100*ok_3d/n:.1f}%)")
print(f"Mean QED Drug-Likeness  : {sum(qeds)/max(1,len(qeds)):.3f} (max={max(qeds) if qeds else 0:.3f})")
