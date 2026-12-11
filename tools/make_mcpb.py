#!/usr/bin/env python3
"""Build the MCP bundles (.mcpb) of a release and write their hashes into server.json.

    python3 tools/make_mcpb.py v0.2.2 [--out DIR]

For each platform it downloads the release's tarball from GitHub, checks it against the release's
SHA256SUMS.txt, and zips the `invntr` binary with a manifest and the icon into
`invntr-<platform>.mcpb`. The zip is byte-for-byte repeatable (fixed times and order), so anyone can
rebuild a bundle from the published tarball and compare hashes. It then sets `version`, the two
download addresses and the two `fileSha256` values in server.json, and the version and the two
tarball hashes that the npm wrapper (packages/invntr-mcp/bin/invntr-mcp.js) checks its download
against.

After it: upload the two .mcpb files to the release, commit server.json and the wrapper, and run the
"Publish to MCP Registry" workflow. docs/RELEASING.md has every step.
"""
import hashlib, io, json, pathlib, re, subprocess, sys, tarfile, zipfile

REPO = "yashodhanmohan/Invntr"
ROOT = pathlib.Path(__file__).resolve().parent.parent
PLATFORMS = [("macos-arm64", "darwin"), ("linux-x86_64", "linux")]


def sha256(b):
    return hashlib.sha256(b).hexdigest()


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1 or not args[0].startswith("v"):
        sys.exit(__doc__)
    tag, version = args[0], args[0][1:]
    out = pathlib.Path(next((a.split("=", 1)[1] for a in sys.argv[1:] if a.startswith("--out=")), "dist-mcpb"))
    out.mkdir(parents=True, exist_ok=True)
    dl = out / "release"
    dl.mkdir(exist_ok=True)
    subprocess.run(["gh", "release", "download", tag, "-R", REPO, "-D", str(dl), "--clobber",
                    "-p", "invntr-*.tar.gz", "-p", "SHA256SUMS.txt"], check=True)
    sums = {line.split()[1]: line.split()[0] for line in (dl / "SHA256SUMS.txt").read_text().splitlines() if line.strip()}
    server = json.loads((ROOT / "server.json").read_text())
    template = json.loads((ROOT / "packaging/mcpb/manifest.json").read_text())
    icon = (ROOT / "packaging/mcpb/icon.png").read_bytes()
    server["version"] = version
    packages = []
    for plat, os_name in PLATFORMS:
        tar_name = f"invntr-{plat}.tar.gz"
        tar_bytes = (dl / tar_name).read_bytes()
        if sha256(tar_bytes) != sums[tar_name]:
            sys.exit(f"{tar_name} does not match the release's SHA256SUMS.txt")
        with tarfile.open(fileobj=io.BytesIO(tar_bytes)) as t:
            binary = t.extractfile("invntr").read()
        manifest = dict(template, version=version, description=server["description"])
        manifest["compatibility"] = {"platforms": [os_name]}
        files = [("manifest.json", (json.dumps(manifest, indent=2) + "\n").encode(), 0o644),
                 ("icon.png", icon, 0o644), ("server/invntr", binary, 0o755)]
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
            for name, data, mode in files:
                info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = (0o100000 | mode) << 16
                z.writestr(info, data)
        bundle = out / f"invntr-{plat}.mcpb"
        bundle.write_bytes(buf.getvalue())
        digest = sha256(buf.getvalue())
        print(f"{digest}  {bundle}  (binary {sha256(binary)[:12]}…, from {tar_name})")
        packages.append({"registryType": "mcpb",
                         "identifier": f"https://github.com/{REPO}/releases/download/{tag}/{bundle.name}",
                         "fileSha256": digest, "transport": {"type": "stdio"}})
    server["packages"] = packages
    (ROOT / "server.json").write_text(json.dumps(server, indent=2, ensure_ascii=False) + "\n")
    print("server.json updated")
    wrapper = ROOT / "packages/invntr-mcp/bin/invntr-mcp.js"
    js = wrapper.read_text()
    js, n = re.subn(r'const VERSION = "[^"]*";', f'const VERSION = "{version}";', js)
    if n != 1:
        sys.exit(f"{wrapper}: expected one VERSION line, found {n}")
    for plat, _ in PLATFORMS:
        tar_name = f"invntr-{plat}.tar.gz"
        js, n = re.subn(r'(file: "' + re.escape(tar_name) + r'",\s*sha256: ")[0-9a-f]{64}(")',
                        lambda m: m.group(1) + sums[tar_name] + m.group(2), js)
        if n != 1:
            sys.exit(f"{wrapper}: expected one pinned hash for {tar_name}, found {n}")
    wrapper.write_text(js)
    print("npm wrapper updated")


if __name__ == "__main__":
    main()
