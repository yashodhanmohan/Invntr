"""Paste blocks into a fresh interactive shell through a pseudo-terminal, as a person would, and report what happened.

    python3 site/paste_test.py SHELL BLOCK [BLOCK ...] [--keep] [--timeout=S] [--env=K=V ...] [--fresh-cargo]

Each BLOCK is a file holding the text a page's Copy button gives (one block per file, pasted in order into one
session). The shell (for example /bin/zsh or /bin/bash) starts interactive (-i) in a new empty folder with a new
empty HOME, a stock PATH plus Rust's ~/.cargo/bin (the pages say the instruments need Rust), TERM and LANG; nothing
else. When the shell switches on bracketed paste (zsh, bash 5), a block is sent the way a terminal sends a paste
(ESC[200~ ... ESC[201~, then Enter); otherwise line by line (bash 3.2, the Mac's /bin/bash). After each block a
marker line is typed and its exit status read back.

Needs: macOS or Linux, Python 3 (standard library only), the shells you name. --fresh-cargo also gives the session
its own empty CARGO_HOME, so crates are downloaded as on a new machine. On a Linux zsh with no start-up files, the
new-user wizard would swallow the first keystroke, so the new HOME gets an empty .zshrc (the wizard's option 0).

Prints one JSON line: per block its exit status, seconds, and any shell errors seen (command not found, no matches
found, parse error, ...). The scratch folder is deleted at the end unless --keep (it can hold gigabytes of builds).
"""
import json
import os
import pty
import re
import select
import shutil
import signal
import sys
import tempfile
import time

ERRORS = [r"command not found", r"no matches found", r"parse error", r"syntax error", r"missing delimiter", r"bad pattern",
          r"unknown file attribute", r"number expected", r"no such file or directory", r"unmatched", r"dquote>", r"quote>"]


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    opts = [a for a in sys.argv[1:] if a.startswith("--")]
    if len(args) < 2:
        sys.exit(__doc__)
    shell, blocks = args[0], args[1:]
    timeout = float(next((o.split("=", 1)[1] for o in opts if o.startswith("--timeout=")), "3600"))
    keep = "--keep" in opts
    extra = dict(o[len("--env="):].split("=", 1) for o in opts if o.startswith("--env="))
    root = tempfile.mkdtemp(prefix="invntr-paste-")
    home, work = os.path.join(root, "home"), os.path.join(root, "work")
    os.makedirs(home)
    os.makedirs(work)
    open(os.path.join(home, ".zshrc"), "w").close()
    real = os.path.expanduser("~")
    env = {"HOME": home, "TERM": "xterm-256color", "LANG": "en_US.UTF-8", "USER": os.environ.get("USER", "user"),
           "PATH": "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:" + os.path.join(real, ".cargo", "bin"),
           "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", os.path.join(real, ".rustup")),
           "CARGO_HOME": os.path.join(root, "cargo") if "--fresh-cargo" in opts else os.environ.get("CARGO_HOME", os.path.join(real, ".cargo")),
           "SHELL": shell}
    env.update(extra)
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(shell, [shell, "-i"], env)
    out = bytearray()

    def pump(t):
        end = time.time() + t
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.2)
            if r:
                try:
                    d = os.read(fd, 65536)
                except OSError:
                    return False
                if not d:
                    return False
                out.extend(d)
        return True

    pump(2.5)
    results = []
    t_all = time.time()
    for k, bf in enumerate(blocks):
        block = open(bf).read().rstrip("\n") + "\n"
        start = len(out)
        if b"\x1b[?2004h" in out:
            os.write(fd, b"\x1b[200~" + block.replace("\n", "\r").encode() + b"\x1b[201~")
            time.sleep(0.3)
            os.write(fd, b"\r")
        else:
            for line in block.splitlines():
                os.write(fd, line.encode() + b"\r")
                time.sleep(0.05)
        time.sleep(0.5)
        os.write(fd, ('echo "__PASTE_""DONE_%d__ $?"\r' % k).encode())
        t0, done = time.time(), None
        while time.time() - t0 < timeout:
            if not pump(1.0):
                break
            m = re.search(rb"__PASTE_DONE_%d__ (\d+)" % k, out)
            if m:
                done = int(m.group(1))
                break
        seg = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07|\r", "", out[start:].decode("utf-8", "replace"))
        errs = sorted({m.group(0).strip()[:160] for p in ERRORS for m in re.finditer(r"[^\n]*" + p + r"[^\n]*", seg, re.I)})
        results.append({"block": os.path.basename(bf), "exit": done, "seconds": round(time.time() - t0, 1), "shell_errors": errs[:8],
                        "tail": seg.strip().splitlines()[-3:-1] if seg.strip() else []})
        if done is None:
            break
    try:
        os.write(fd, b"exit\r")
        pump(1.0)
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass
    log = out.decode("utf-8", "replace")
    if keep:
        open(os.path.join(root, "session.log"), "w").write(log)
    else:
        shutil.rmtree(root, ignore_errors=True)
    print(json.dumps({"shell": shell, "seconds": round(time.time() - t_all, 1), "blocks": results,
                      "kept": root if keep else None}))


if __name__ == "__main__":
    main()
