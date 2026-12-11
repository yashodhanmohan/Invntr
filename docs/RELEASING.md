# Cutting a release

A release is a tag `vX.Y.Z` on `main`. The tag builds the binaries; the MCP bundles and the MCP
Registry listing follow by hand, because the listing needs the hashes of files that only exist
after the build.

1. **Bump the version** to `X.Y.Z` in `Cargo.toml` (twice: the package and its
   `invntr-registry-core` dependency), `crates/registry-core/Cargo.toml`, `README.md`, and
   `packages/invntr-mcp` (`package.json`, `bin/invntr-mcp.js`, `README.md`). Run
   `cargo build --release` so both `Cargo.lock` files follow. Leave `server.json` alone for now.
2. **Test on macOS and Linux**: `cargo test --workspace`, `python3 tests/e2e.py target/release/invntr`
   and `sh tools/check_maths.sh`. Both machines must pass.
3. **Merge the bump through a pull request, then tag the merged commit on `main`** (a squash merge
   makes a new commit, so tag that one, not the branch): `git tag vX.Y.Z <commit> && git push origin vX.Y.Z`. The "Release Invntr Binaries"
   workflow builds `invntr-macos-arm64.tar.gz` and `invntr-linux-x86_64.tar.gz`, writes
   `SHA256SUMS.txt` and publishes the GitHub Release.
4. **Check the released binaries**, not your own build: in an empty folder,
   `curl -fsSL https://invntr.dev/install.sh | sh`, then `invntr --version`, `invntr init`, install
   and admit one registry instrument, and replay one paper recipe from `examples/papers/`.
5. **Build the MCP bundles**: `python3 tools/make_mcpb.py vX.Y.Z`. It checks each tarball against
   `SHA256SUMS.txt`, writes `dist-mcpb/invntr-<platform>.mcpb` (repeatable byte for byte) and sets
   the version, addresses and hashes in `server.json`. It also sets the version and the two tarball
   hashes that the npm wrapper (`packages/invntr-mcp/bin/invntr-mcp.js`) checks its download against.
6. **Upload them**: `gh release upload vX.Y.Z dist-mcpb/*.mcpb`.
7. **Commit `server.json` and the npm wrapper** through a pull request, and when it is merged run
   the "Publish to MCP Registry" workflow (`gh workflow run publish-mcp.yml`).
8. **Write the release notes** on the GitHub Release: what changed for someone using Invntr, in
   plain words, then the generated change list.

Not automatic yet: crates.io (`invntr`, `invntr-registry-core`) and npm (`invntr-mcp`) are prepared
in the repository but not published.
