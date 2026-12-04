"""Render the home page's pictures from real runs (site/assets/renders/, site/data/renders.json).

    python3 site/record_renders.py --bin <folder with bench> --instruments <built instruments>
                                   [--view <bench-view>] [--style gate] [--only a b]

Each picture is the scene.glb a journalled run wrote, rendered by bench-view in its gate (Shrine-gate
hologram) style. Gallery stills are plain (the page crops them); `turntable` instruments also get 36
labelled frames around the vertical axis, captioned with the instrument and run id. Pictures
are WebP, without the window's film grain (noise does not compress). The run's inputs, readings and id
are saved beside the picture, so every image on the site has its receipt.
"""
import os
import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

SITE = Path(__file__).resolve().parent
OUT = SITE / "assets" / "renders"

# instrument: which inputs (a selftest case's, or the defaults), camera, and whether to spin it.
PDB = os.environ.get("INVNTR_PDB_DIR", "pdb")  # folder of downloaded PDB files
BRACKET = {"name": "bracket", "part": {"kind": "extrude", "outline": [[0, 0], [120, 0], [120, 40], [0, 40]],
                                      "holes": [{"center": [30, 20], "radius": 6}, {"center": [95, 20], "radius": 8}],
                                      "fillets": [{"at": [120, 0], "radius": 12}, {"at": [120, 40], "radius": 12}], "thickness": 8},
           "material": {"E": 200000, "nu": 0.3, "yield": 250}, "mesh_size": 2.5, "convergence": False,
           "supports": [{"at": {"plane": "x", "at": 0}}],
           "loads": [{"kind": "bearing", "at": {"hole": {"center": [95, 20, 0], "axis": "z", "radius": 8}}, "force": [0, -2000, 0]}]}

SPECS = {
    "fea3d": {"inputs": BRACKET, "turntable": True},
    "pdb_parse": {"imports": [f"{PDB}/1IEP.pdb"], "inputs": {"structure_file": "@IMPORT0/1IEP.pdb"}, "turntable": True},
    "gear_train": {"inputs": {}, "turntable": True},
    "molecule3d": {"inputs": {"smiles": "Cc1ccc(NC(=O)c2ccc(CN3CCN(C)CC3)cc2)cc1Nc1nccc(-c2cccnc2)n1 imatinib"}},
    "kabsch_align": {"imports": [f"{PDB}/1IEP.pdb", f"{PDB}/3IK3.pdb"],
                     "inputs": {"chain": "A", "reference_file": "@IMPORT0/1IEP.pdb", "mobile_file": "@IMPORT1/3IK3.pdb"}},
    "arm": {"case": 0},
    "channel2d": {"case": 0},
    "acoustics": {"case": 6, "turntable": True},
    "transducer": {"case": 0},
    "strip": {"case": 0},
    "surface_finish": {"case": 1},
    "trajectory": {"inputs": {}},
    "optics": {"case": 4},
    "buckled_beam": {"case": 0},
    "elastica": {"case": 0},
}


def sh(*a, env=None, timeout=900):
    return subprocess.run(list(a), capture_output=True, text=True, env=env, timeout=timeout)


def webp(png, dst, q=80):
    # WebP: a dark hologram frame is ~40 KB here against ~140 KB as JPEG (cwebp from libwebp).
    sh("cwebp", "-quiet", "-q", str(q), "-m", "6", str(png), "-o", str(dst))


def one(binf, view, style, src, name, spec):
    tmp = Path(tempfile.mkdtemp(prefix=f"bench-render-{name}-"))
    try:
        inst = tmp / "i"
        shutil.copytree(src / name, inst / name)
        m = json.loads((src / name / "instrument.json").read_text())
        for h in (m.get("hash_files") or []) + (m.get("command") or []):
            if h.startswith("{dir}/../") and not h.startswith("{dir}/../_lib"):
                sib = h[len("{dir}/../"):].split("/")[0]
                if not (inst / sib).exists():
                    shutil.copytree(src / sib, inst / sib)
        if (src / "_lib").is_dir():
            shutil.copytree(src / "_lib", inst / "_lib")
        env = {"INVNTR_LAB": str(tmp / "lab"), "BENCH_INSTRUMENTS": str(inst), "PATH": "/usr/bin:/bin:/opt/homebrew/bin"}
        sh(f"{binf}/bench", "admit", name, env=env)
        inputs = json.loads(json.dumps(spec.get("inputs") or {}))
        for k, path in enumerate(spec.get("imports") or []):
            q = sh(f"{binf}/bench", "import", path, "--note=RCSB PDB, public domain", env=env)
            rid = json.loads(q.stdout[q.stdout.index("{"):])["run"]
            inputs = json.loads(json.dumps(inputs).replace(f"@IMPORT{k}/", f"@{rid}/"))
        if "case" in spec:
            inputs = m["selftest"][spec["case"]].get("inputs") or {}
        p = sh(f"{binf}/bench", "run", name, *[f"{k}={json.dumps(v)}" for k, v in (inputs or {}).items()], env=env)
        rec = json.loads(p.stdout[p.stdout.index("{"):])
        if rec.get("status") != "ok":
            return name, {"error": rec.get("error") or rec.get("status")}
        # The fingerprint of the code that made this run, from the journal (the registry matches on it).
        jrec = [json.loads(l) for l in (tmp / "lab" / "journal.jsonl").read_text().splitlines() if l.strip()]
        jrun = next((j for j in jrec if j.get("id") == rec["run"]), {})
        rec["instrument_hash"] = jrun.get("instrument_hash")
        # How long the instrument took for this run, on this machine (the kernel's own timing).
        rec["duration_s"] = jrun.get("duration_s")
        glb = tmp / "scene.glb"
        q = sh(f"{binf}/bench", "file", rec["run"], "scene.glb", str(glb), env=env)
        if not glb.exists():
            return name, {"error": "no scene.glb: " + (q.stderr or q.stdout)[-200:]}
        OUT.mkdir(parents=True, exist_ok=True)
        caption = f"{(m.get('present') or {}).get('title') or name}  {rec['run']}"
        r = sh(view, "render", str(glb), str(tmp / "still.png"), "--size", "1200x800", "--style", style, "--plain", "--no-grain")
        if not (tmp / "still.png").exists():
            return name, {"error": "render failed: " + (r.stderr or r.stdout)[-200:]}
        webp(tmp / "still.png", OUT / f"{name}.webp")
        frames = 0
        if spec.get("turntable"):
            (OUT / f"{name}-spin").mkdir(exist_ok=True)
            for k in range(36):
                fpng = tmp / f"f{k}.png"
                sh(view, "render", str(glb), str(fpng), "--size", "960x720", "--azimuth", str(k * 10), "--style", style, "--caption", caption, "--label-scale", "1.4", "--no-grain")
                webp(fpng, OUT / f"{name}-spin" / f"{k:02d}.webp", q=78)
                frames += 1
        vals = {}
        for k, v in (rec.get("values") or {}).items():
            if isinstance(v, (int, float, str, bool)):
                vals[k] = v
            elif isinstance(v, dict) and k == "summary":
                vals.update({f"summary.{kk}": vv for kk, vv in v.items() if isinstance(vv, (int, float, str, bool))})
        return name, {"run": rec["run"], "instrument_hash": rec.get("instrument_hash"), "duration_s": rec.get("duration_s"), "inputs": rec.get("inputs"), "values": vals, "frames": frames,
                      "triangles": (r.stdout.split(":")[-1].strip() if r.stdout else ""), "style": style, "image": f"assets/renders/{name}.webp"}
    except Exception as e:
        return name, {"error": str(e)[:300]}
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True)
    ap.add_argument("--instruments", required=True)
    ap.add_argument("--view", help="the bench-view program (default: beside bench)")
    ap.add_argument("--style", default="gate")
    ap.add_argument("--only", nargs="*")
    a = ap.parse_args()
    view = a.view or f"{a.bin}/bench-view"
    path = SITE / "data" / "renders.json"
    data = json.loads(path.read_text()) if path.exists() else {}
    for name in a.only or list(SPECS):
        n, res = one(a.bin, view, a.style, Path(a.instruments), name, SPECS[name])
        data[n] = res
        print(f"{n:14s} {res.get('error') or (res['run'] + '  ' + res['triangles'] + ('  +36 frames' if res['frames'] else ''))}", flush=True)
    path.write_text(json.dumps(dict(sorted(data.items())), indent=1) + "\n")


if __name__ == "__main__":
    main()
