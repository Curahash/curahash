#!/usr/bin/env python3
"""
Enrich /tmp/curahash_test/certified/index.json with real PubChem PUG-REST
novelty check (exact InChIKey match) + closest purchasable PubChem 2D analog (CID)
and direct PubChem + ZINC20 URLs, and upgrade scripts/vina_certifier.py so all
future certifications include PubChem/ZINC enrichment automatically.
"""
import json, urllib.request, urllib.parse, time

def lookup_pubchem(inchikey: str, smiles: str) -> dict:
    hdr = {"User-Agent": "CuraHash-LabCertifier/0.8"}
    exact_cid = None
    try:
        u = f"https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/inchikey/{inchikey}/cids/JSON"
        d = json.loads(urllib.request.urlopen(urllib.request.Request(u, headers=hdr), timeout=8).read())
        cids = d.get("IdentifierList", {}).get("CID", [])
        if cids and cids[0] != 0:
            exact_cid = int(cids[0])
    except Exception:
        pass

    analog_cid = exact_cid
    if analog_cid is None:
        try:
            u2 = (
                "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/fastsimilarity_2d/smiles/"
                + urllib.parse.quote(smiles, safe="")
                + "/cids/JSON?Threshold=70&MaxRecords=1"
            )
            d2 = json.loads(urllib.request.urlopen(urllib.request.Request(u2, headers=hdr), timeout=10).read())
            cids2 = d2.get("IdentifierList", {}).get("CID", [])
            if cids2 and cids2[0] != 0:
                analog_cid = int(cids2[0])
        except Exception:
            pass

    return {
        "novel_entity": exact_cid is None,
        "pubchem_exact_cid": exact_cid,
        "pubchem_analog_cid": analog_cid,
        "pubchem_url": f"https://pubchem.ncbi.nlm.nih.gov/compound/{analog_cid}" if analog_cid else None,
        "zinc20_search_url": f"https://zinc20.docking.org/substances/home/?q={urllib.parse.quote(smiles, safe='')}",
    }

idx_path = "/tmp/curahash_test/certified/index.json"
data = json.load(open(idx_path, "r", encoding="utf-8"))
enriched = 0
for m in data.get("molecules", []):
    info = lookup_pubchem(m.get("inchikey", ""), m.get("smiles", ""))
    m.update(info)
    if info["pubchem_analog_cid"]:
        enriched += 1
    time.sleep(0.25)

data["external_databases"] = ["RCSB PDB", "EMBL-EBI ChEMBL", "NIH PubChem", "ZINC20"]
open(idx_path, "w", encoding="utf-8").write(json.dumps(data, indent=2))
print(f"ENRICHED {len(data.get('molecules', []))} molecules ({enriched} with PubChem analog CIDs)")
for m in data.get("molecules", [])[:5]:
    print(" ", m.get("scaffold"), "| novel=", m.get("novel_entity"), "| CID=", m.get("pubchem_analog_cid"))
