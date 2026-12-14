#!/usr/bin/env python3
"""Package pure-Rust cross-platform Invntr instruments into a verified shelf tarball.

Reads `instruments/` in the repository, builds any unbuilt standalone Rust source
packages (those carrying a top-level `Cargo.toml`) using `invntr build`, excludes
instruments requiring external/OS-only binaries (`solid`, `drawing`, `fea3d`, `circuit`)
and the 63 MB `draft` binary (unless `--full` is passed), strips any non-closed artifacts
(`target/`, `__pycache__/`, `.pyc`, `._*`, `.DS_Store`, symlinks), writes a deterministic
tarball rooted at `instruments/<name>/...`, and verifies the extracted tree passes
`invntr list` with zero broken instruments.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

EXTERNAL_ONLY = {"solid", "drawing", "fea3d", "circuit"}
HEAVY_PACK = {"draft"}
SKIP_DIRS = {"target", "__pycache__", ".git", ".venv"}


def platform_label() -> str:
    sysname = os.uname().sysname
    machine = os.uname().machine
    if sysname == "Darwin" and machine in ("arm64", "aarch64"):
        return "macos-arm64"
    if sysname == "Linux" and machine in ("x86_64", "amd64"):
        return "linux-x86_64"
    return f"{sysname.lower()}-{machine.lower()}"


def is_clean_rel(rel: Path, is_source_pkg: bool, built_progs: set[str]) -> bool:
    parts = rel.parts
    if not parts:
        return False
    if any(p in SKIP_DIRS for p in parts):
        return False
    name = parts[-1]
    if name == ".DS_Store" or name.startswith("._"):
        return False
    lower = name.lower()
    if lower.endswith((".pyc", ".pyo", ".so", ".dylib", ".dll", ".pyd")):
        return False
    if parts[0] == "bin":
        if len(parts) != 2:
            return False
        if is_source_pkg and name not in built_progs:
            return False
    return True


def collect_instruments(repo: Path, include_draft: bool, invntr_bin: Path | None) -> list[Path]:
    root = repo / "instruments"
    selected: list[Path] = []
    excluded = set(EXTERNAL_ONLY)
    if not include_draft:
        excluded |= HEAVY_PACK

    for d in sorted(root.iterdir()):
        if not d.is_dir() or d.name in excluded:
            continue
        mpath = d / "instrument.json"
        if not mpath.is_file():
            continue
        manifest = json.loads(mpath.read_text())
        cmd = manifest.get("command") or []
        if not cmd:
            continue
        prog = None
        if isinstance(cmd[0], str) and cmd[0].startswith("{dir}/bin/"):
            prog = cmd[0].split("/")[-1]
        is_src = (d / "Cargo.toml").is_file()
        if prog and not (d / "bin" / prog).is_file():
            if is_src and invntr_bin is not None:
                print(f"Building standalone instrument {d.name} via {invntr_bin} ...", file=sys.stderr)
                subprocess.run(
                    [str(invntr_bin), "build", d.name],
                    cwd=repo,
                    env={**os.environ, "INVNTR_INSTRUMENTS": str(root)},
                    check=True,
                )
            else:
                raise SystemExit(
                    f"instrument {d.name} is missing {d / 'bin' / prog}; run `sh packs/install.sh` first"
                )
        selected.append(d)
    return selected


def build_tar_gz(repo: Path, selected: list[Path], out_path: Path) -> tuple[int, int]:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_out = out_path.with_suffix(".tmp")
    count_files = 0
    with tarfile.open(tmp_out, mode="w:gz", compresslevel=9, format=tarfile.PAX_FORMAT) as tf:
        for d in selected:
            manifest = json.loads((d / "instrument.json").read_text())
            is_src = (d / "Cargo.toml").is_file()
            built_progs = {
                e[len("{dir}/bin/") :]
                for e in (manifest.get("hash_files") or []) + manifest.get("command", [])[:1]
                if isinstance(e, str) and e.startswith("{dir}/bin/")
            }
            files: list[Path] = []
            for p in sorted(d.rglob("*")):
                st = p.lstat()
                if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
                    continue
                rel = p.relative_to(d)
                if is_clean_rel(rel, is_src, built_progs):
                    files.append(p)
            for p in files:
                rel = p.relative_to(d)
                arcname = f"instruments/{d.name}/{rel.as_posix()}"
                data = p.read_bytes()
                ti = tarfile.TarInfo(name=arcname)
                ti.size = len(data)
                ti.mtime = 0
                ti.uid = 0
                ti.gid = 0
                ti.uname = ""
                ti.gname = ""
                ti.mode = 0o755 if (rel.parts[0] == "bin" or os.access(p, os.X_OK)) else 0o644
                tf.addfile(ti, io.BytesIO(data))
                count_files += 1
    tmp_out.replace(out_path)
    return len(selected), count_files


def verify_tarball(out_path: Path, invntr_bin: Path, want_count: int) -> None:
    with tempfile.TemporaryDirectory(prefix="invntr-shelf-verify-") as tmpdir:
        tmp = Path(tmpdir)
        with tarfile.open(out_path, "r:gz") as tf:
            try:
                tf.extractall(tmp, filter="data")
            except TypeError:
                tf.extractall(tmp)
        lab_dir = tmp / "lab"
        inst_dir = tmp / "instruments"
        res = subprocess.run(
            [str(invntr_bin), "list"],
            env={**os.environ, "INVNTR_LAB": str(lab_dir), "INVNTR_INSTRUMENTS": str(inst_dir)},
            capture_output=True,
            text=True,
            check=True,
        )
        data = json.loads(res.stdout)
        broken = data.get("broken") or []
        insts = data.get("instruments") or []
        if broken:
            raise SystemExit(f"shelf tarball has broken instruments: {broken}")
        if len(insts) != want_count:
            raise SystemExit(f"expected {want_count} instruments in shelf tarball, found {len(insts)}")
        bad_hashes = [item.get("name") for item in insts if not item.get("instrument_hash") or item.get("admission") != "not admitted"]
        if bad_hashes:
            raise SystemExit(f"shelf tarball has unhashable/unclosed instruments: {bad_hashes}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--repo", default=str(Path(__file__).resolve().parent.parent))
    ap.add_argument("--invntr", help="Path to invntr binary (for building standalone pkgs and verifying tarball)")
    ap.add_argument("--out", help="Output .tar.gz path (default dist/invntr-shelf-<platform>.tar.gz)")
    ap.add_argument("--full", action="store_true", help="Include 63 MB draft instrument in the shelf tarball")
    args = ap.parse_args()

    repo = Path(args.repo).resolve()
    invntr_bin = Path(args.invntr).resolve() if args.invntr else None
    if invntr_bin is None:
        cand = repo / "target" / "release" / "invntr"
        if cand.is_file():
            invntr_bin = cand
    out_path = Path(args.out) if args.out else repo / "dist" / f"invntr-shelf-{platform_label()}.tar.gz"
    out_path = out_path.resolve()

    selected = collect_instruments(repo, args.full, invntr_bin)
    n_inst, n_files = build_tar_gz(repo, selected, out_path)
    if invntr_bin is not None:
        verify_tarball(out_path, invntr_bin, n_inst)

    digest = hashlib.sha256(out_path.read_bytes()).hexdigest()
    size_mb = out_path.stat().st_size / (1024 * 1024)
    print(f"Packed {n_inst} instruments ({n_files} files) -> {out_path} ({size_mb:.2f} MiB, sha256={digest})")


if __name__ == "__main__":
    main()
