# CuraHash — Saison 2 : Cancer, Alzheimer & Parkinson (Panel HOLO 10/10 Validé)

> **Avertissement scientifique :** Tous les criblages CuraHash produisent exclusivement des **candidats *in silico*** (docking moléculaire computationnel). Aucune molécule ne peut être qualifiée d'efficace cliniquement sans essais expérimentaux *in vitro* puis *in vivo* en laboratoire indépendant.

## Méthodologie de calibration (`3.1-holo10-strict`)
- **Structures sources :** 10 structures cristallographiques expérimentales HOLO (RCSB PDB, licence CC0-1.0) avec ligand co-cristallisé non covalent.
- **Préparation récepteur :** Hydrogènes polaires explicites (`HD`) + typage AutoDock4 + cofacteurs physiologiques conservés (`FAD` sur MAO-B).
- **Contrôle positif (self-docking) :** Re-docking du ligand natif à partir du SMILES canonique RCSB CCD (conformère 3D frais ETKDGv3, sans fuite de coordonnées) via AutoDock Vina 1.2.7, puis calcul du RMSD atomes lourds symétrie-aware (`RDKit rdMolAlign.CalcRMS`).
- **Critère strict :** `RMSD < 2,00 Å` obligatoire. **10/10 cibles validées entre `0,495 Å` et `1,459 Å`.**

## Panel validé (10/10 PASS)

| ID | Maladie | Code PDB | Ligand natif | Cible protéique | RMSD HOLO mesuré | Statut |
|----|---------|----------|--------------|-----------------|------------------|--------|
| `TARGET-001` | **Cancer** | `3OG7` | `032` | BRAF V600E Kinase (Holo Vemurafenib) | **0.559 Å** | `PASS` |
| `TARGET-002` | **Cancer** | `2HYY` | `STI` | BCR-ABL1 Tyrosine Kinase (Holo Imatinib) | **0.778 Å** | `PASS` |
| `TARGET-003` | **Cancer** | `3ERT` | `OHT` | Estrogen Receptor Alpha (Holo Tamoxifen) | **1.160 Å** | `PASS` |
| `TARGET-004` | **Cancer** | `5DS3` | `09L` | PARP1 Catalytic Domain (Holo Olaparib) | **1.459 Å** | `PASS` |
| `TARGET-005` | **Alzheimer** | `4EY7` | `E20` | Human AChE Acetylcholinesterase (Holo E20) | **0.495 Å** | `PASS` |
| `TARGET-006` | **Alzheimer** | `4EY6` | `GNT` | Human AChE Acetylcholinesterase (Holo GNT) | **0.766 Å** | `PASS` |
| `TARGET-007` | **Alzheimer** | `2ZJM` | `F1M` | Human BACE1 Beta-Secretase (Holo F1M) | **1.147 Å** | `PASS` |
| `TARGET-008` | **Parkinson** | `4A79` | `P1B` | Human MAO-B Monoamine Oxidase B (Holo P1B) | **0.729 Å** | `PASS` |
| `TARGET-009` | **Parkinson** | `3PBL` | `ETQ` | Human Dopamine D3 Receptor (Holo Eticlopride) | **1.265 Å** | `PASS` |
| `TARGET-010` | **Parkinson** | `2V5Z` | `SAG` | Human MAO-B Monoamine Oxidase B (Holo SAG) | **1.386 Å** | `PASS` |

## Fichiers générés (prêts à activer sans changer le mineur `v1.1.0`)
- `campaign_onco_neuro.json` — Manifeste complet (10 cibles, SHA256 PDB, centres de poche, RMSD mesurés, 64 atomes MolHash-V3).
- `pdb_pockets_onco_neuro.rs` — Module Rust prêt à brancher dans `crates/cura-pouw` pour activer la Saison 2.
- `vina_certifier_onco_neuro.py` — Certifieur strict complet (`3.1-holo10-strict` : Vina 1.2.7 + Vinardo + decoys appariés + RDKit PAINS/Brenk/Lipinski/Veber + SA Score + mise à jour dynamique).
- `data_pdb/*.pdb` & `*_holo_v3_hd.pdbqt` — Récepteurs préparés prêts à l'emploi.
