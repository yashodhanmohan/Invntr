#!/usr/bin/env node
"use strict";

const crypto = require("crypto");
const fs = require("fs");
const https = require("https");
const os = require("os");
const path = require("path");
const { execFileSync, spawn } = require("child_process");

const VERSION = "0.2.3";
const BASE_URL = `https://github.com/yashodhanmohan/Invntr/releases/download/v${VERSION}`;

const ASSETS = {
  "darwin-arm64": {
    file: "invntr-macos-arm64.tar.gz",
    sha256: "5bd0ae4ed6ea3649bfd99258fff5311e95f3ca095307ea1a53ebcef26edc5a6d",
  },
  "linux-x64": {
    file: "invntr-linux-x86_64.tar.gz",
    sha256: "56183ee66257a03a73457255a14ca1934645feac4ac4cd9a9853b75ec2d9c3e2",
  },
};

function cacheRoot() {
  return process.env.XDG_CACHE_HOME
    ? path.join(process.env.XDG_CACHE_HOME, "invntr-mcp")
    : path.join(os.homedir(), ".cache", "invntr-mcp");
}

function defaultWorkspace() {
  const base = process.env.XDG_DATA_HOME
    ? path.join(process.env.XDG_DATA_HOME, "invntr-mcp")
    : path.join(os.homedir(), ".local", "share", "invntr-mcp");
  return path.join(base, "workspace");
}

function download(url, dest, redirects = 0) {
  if (redirects > 8) {
    return Promise.reject(new Error("Too many redirects downloading invntr binary"));
  }
  return new Promise((resolve, reject) => {
    https
      .get(url, { headers: { "User-Agent": `invntr-mcp/${VERSION}` } }, (res) => {
        if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
          res.resume();
          resolve(download(res.headers.location, dest, redirects + 1));
          return;
        }
        if (res.statusCode !== 200) {
          res.resume();
          reject(new Error(`HTTP ${res.statusCode} fetching ${url}`));
          return;
        }
        const hash = crypto.createHash("sha256");
        const out = fs.createWriteStream(dest);
        res.on("data", (chunk) => hash.update(chunk));
        res.pipe(out);
        out.on("finish", () => out.close(() => resolve(hash.digest("hex"))));
        out.on("error", reject);
      })
      .on("error", reject);
  });
}

async function ensureBinary() {
  const key = `${process.platform}-${process.arch}`;
  const asset = ASSETS[key];
  if (!asset) {
    throw new Error(
      `Unsupported platform ${key}. Prebuilt binaries exist for darwin-arm64 and linux-x64; build from source via 'cargo install invntr' (https://invntr.dev).`
    );
  }

  const versionDir = path.join(cacheRoot(), `v${VERSION}`);
  const binPath = path.join(versionDir, "invntr");
  if (fs.existsSync(binPath)) {
    return binPath;
  }

  fs.mkdirSync(versionDir, { recursive: true });
  const tmpDir = fs.mkdtempSync(path.join(versionDir, "dl-"));
  const tgzPath = path.join(tmpDir, asset.file);

  try {
    const url = `${BASE_URL}/${asset.file}`;
    const gotSha = await download(url, tgzPath);
    if (gotSha !== asset.sha256) {
      throw new Error(
        `SHA-256 mismatch for ${asset.file}: expected ${asset.sha256}, got ${gotSha}`
      );
    }
    execFileSync("tar", ["-xzf", tgzPath, "-C", tmpDir], { stdio: "ignore" });
    const extracted = path.join(tmpDir, "invntr");
    if (!fs.existsSync(extracted)) {
      throw new Error(`Archive ${asset.file} did not contain invntr binary`);
    }
    fs.chmodSync(extracted, 0o755);
    const staged = path.join(versionDir, `invntr.${process.pid}.tmp`);
    fs.copyFileSync(extracted, staged);
    fs.chmodSync(staged, 0o755);
    fs.renameSync(staged, binPath);
    return binPath;
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

async function main() {
  const userArgs = process.argv.slice(2);
  const binPath = await ensureBinary();

  // If invoked with --version / -V / help, pass straight through to the CLI.
  if (userArgs.includes("--version") || userArgs.includes("-V")) {
    const r = spawn(binPath, userArgs, { stdio: "inherit" });
    r.on("exit", (code) => process.exit(code ?? 1));
    return;
  }

  // Ensure an initialized lab directory exists so MCP clients work with zero manual setup.
  const env = { ...process.env };
  let cwd = process.cwd();
  if (!env.INVNTR_LAB && !fs.existsSync(path.join(cwd, "lab"))) {
    cwd = defaultWorkspace();
    fs.mkdirSync(cwd, { recursive: true });
    if (!fs.existsSync(path.join(cwd, "lab"))) {
      execFileSync(binPath, ["init"], { cwd, stdio: "ignore" });
    }
    env.INVNTR_LAB = path.join(cwd, "lab");
  }

  const hasMaxInline = userArgs.some((a) => a.startsWith("--max-inline-tools"));
  const mcpArgs = ["mcp", ...(hasMaxInline ? [] : ["--max-inline-tools=20"]), ...userArgs];

  const child = spawn(binPath, mcpArgs, { cwd, env, stdio: "inherit" });
  for (const sig of ["SIGINT", "SIGTERM"]) {
    process.on(sig, () => {
      if (!child.killed) child.kill(sig);
    });
  }
  child.on("exit", (code, signal) => {
    if (signal) process.kill(process.pid, signal);
    process.exit(code ?? 0);
  });
}

main().catch((err) => {
  process.stderr.write(`invntr-mcp error: ${err.message}\n`);
  process.exit(1);
});
