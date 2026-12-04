# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "rdkit==2025.3.6"]
# ///
"""Bench instrument: molecules in 3D. SMILES -> RDKit ETKDG conformer, minimised with MMFF94 (or
UFF), seeded so a replay gives the same coordinates. Writes scene.glb (ball and stick, CPK
colours, angstroms, molecules side by side) and molecules3d.sdf (3D coordinates)."""
import json
import os
import sys

import numpy as np

sys.path.insert(0, os.path.join(os.environ.get("BENCH_INSTRUMENT_DIR", os.path.dirname(__file__)), "..", "_lib"))
from bench_scene import Builder, Scene, cylinder, sphere  # noqa: E402

from rdkit import Chem  # noqa: E402
from rdkit.Chem import AllChem  # noqa: E402

CPK = {"H": (235, 235, 235), "C": (70, 72, 76), "N": (48, 80, 248), "O": (230, 30, 30), "S": (225, 200, 40), "P": (255, 128, 0), "F": (80, 200, 80),
       "Cl": (40, 190, 40), "Br": (150, 35, 30), "I": (120, 20, 160), "B": (255, 170, 170), "Si": (200, 170, 130)}
RADIUS = {"H": 0.24}


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
lines = [l.strip() for l in req["smiles"].splitlines() if l.strip() and not l.strip().startswith("#")]
if not lines:
    fail("no SMILES", "pass smiles: one per line, optionally followed by a name")
scene = Scene("molecules", "Å")
atoms_b, bonds_b = Builder(), Builder()
writer = Chem.SDWriter("out_mol.sdf") if False else None
os.makedirs("out", exist_ok=True)
sdf = Chem.SDWriter("out/molecules3d.sdf")
results = []
x_offset = 0.0
for n, line in enumerate(lines):
    smi, _, name = line.partition(" ")
    name = name.strip() or f"mol{n + 1}"
    m = Chem.MolFromSmiles(smi)
    if m is None:
        fail(f"line {n + 1}: RDKit cannot read {smi!r}", "check the SMILES")
    mh = Chem.AddHs(m)
    params = AllChem.ETKDGv3()
    params.randomSeed = int(req["seed"])
    if AllChem.EmbedMolecule(mh, params) != 0:
        fail(f"{name}: no 3D embedding found", "try another seed")
    ff = req["forcefield"]
    if ff == "mmff" and AllChem.MMFFHasAllMoleculeParams(mh):
        props = AllChem.MMFFGetMoleculeProperties(mh)
        field = AllChem.MMFFGetMoleculeForceField(mh, props)
    else:
        ff = "uff"
        field = AllChem.UFFGetMoleculeForceField(mh)
    field.Minimize(maxIts=int(req["max_iterations"]))
    energy = field.CalcEnergy()
    pos = mh.GetConformer().GetPositions()
    pos = pos - pos.mean(0)
    span = pos.max(0) - pos.min(0)
    shift = np.array([x_offset - pos.min(0)[0], 0, 0])
    x_offset += span[0] + 2.5
    heavy = [a.GetIdx() for a in mh.GetAtoms() if a.GetSymbol() != "H"]
    for a in mh.GetAtoms():
        el = a.GetSymbol()
        atoms_b.add(sphere(pos[a.GetIdx()] + shift, RADIUS.get(el, 0.38), CPK.get(el, (200, 120, 200)), 10, 16))
    lengths = []
    for b in mh.GetBonds():
        i, j = b.GetBeginAtomIdx(), b.GetEndAtomIdx()
        pi, pj = pos[i] + shift, pos[j] + shift
        mid = (pi + pj) / 2
        bonds_b.add(cylinder(pi, mid, 0.11, CPK.get(mh.GetAtomWithIdx(i).GetSymbol(), (200, 120, 200)), 12))
        bonds_b.add(cylinder(mid, pj, 0.11, CPK.get(mh.GetAtomWithIdx(j).GetSymbol(), (200, 120, 200)), 12))
        if i in heavy and j in heavy:
            lengths.append(float(np.linalg.norm(pos[i] - pos[j])))
    hp = pos[heavy]
    if len(hp) >= 3:
        c = hp - hp.mean(0)
        normal = np.linalg.svd(c)[2][-1]
        planarity = float(np.sqrt(np.mean((c @ normal) ** 2)))
    else:
        planarity = 0.0
    mh.SetProp("_Name", name)
    mh.SetProp("ENERGY_KCAL_MOL", f"{energy:.4f}")
    mh.SetProp("FORCEFIELD", ff)
    sdf.write(mh)
    results.append({"name": name, "atoms": mh.GetNumAtoms(), "heavy_atoms": len(heavy), "forcefield": ff, "energy_kcal_mol": energy,
                    "heavy_bond_min": min(lengths) if lengths else None, "heavy_bond_max": max(lengths) if lengths else None,
                    "heavy_bond_mean": float(np.mean(lengths)) if lengths else None, "planarity_rms": planarity})
sdf.close()
atoms_b.into(scene, "atoms")
bonds_b.into(scene, "bonds")
open("out/scene.glb", "wb").write(scene.to_glb())
lo, hi = scene.bounds()
values = {"count": len(results), "scene": {"file": "scene.glb", "triangles": scene.triangles(), "bounds_min": lo, "bounds_max": hi, "unit": "Å"}}
if len(results) == 1:
    values.update({k: v for k, v in results[0].items()})
else:
    values["molecules"] = results
json.dump({"values": values}, open("result.json", "w"))
