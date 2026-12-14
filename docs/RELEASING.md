# Cutting a release

A release starts from a tag `vX.Y.Z` on `main`. The tag builds the binary and shelf tarballs. You build and publish the MCP bundles and Registry listing by hand afterward, because `server.json` needs the hashes of built assets.

1. **Bump versions to `X.Y.Z`.** Edit `Cargo.toml` (both `version` and the `invntr-registry-core` dependency), `crates/registry-core/Cargo.toml`, `README.md`, and `packages/invntr-mcp` (`package.json`, `bin/invntr-mcp.js`, `README.md`). Run `cargo build --release` and check `crates/registry-worker` so both `Cargo.lock` files update. Leave `server.json` unchanged for now.
2. **Test on macOS and Linux.** Run `cargo test --workspace --locked`, `python3 tests/e2e.py target/release/invntr`, and `sh tools/check_maths.sh`. Both platforms must pass.
3. **Merge and tag the commit on `main`.** Merge the version-bump pull request, then tag the new squash commit on `main`: `git tag vX.Y.Z <commit> && git push origin vX.Y.Z`. The "Release Invntr Binaries" workflow builds `invntr-macos-arm64.tar.gz`, `invntr-linux-x86_64.tar.gz`, `invntr-shelf-macos-arm64.tar.gz`, `invntr-shelf-linux-x86_64.tar.gz`, and `SHA256SUMS.txt`.
4. **Verify the published release binaries.** In a clean folder without `cargo`, run `curl -fsSL https://invntr.dev/install.sh | sh`. Verify `invntr --version`, run `invntr init`, admit one cached shelf instrument, and replay a showcase or paper recipe.
5. **Build the MCP bundles.** Run `python3 tools/make_mcpb.py vX.Y.Z`. The script checks each binary tarball against `SHA256SUMS.txt` and builds `dist-mcpb/invntr-<platform>.mcpb`. It updates `server.json` and the hashes inside `packages/invntr-mcp/bin/invntr-mcp.js`.
6. **Upload the MCP bundles.** Run `gh release upload vX.Y.Z dist-mcpb/*.mcpb`.
7. **Publish to the MCP Registry.** Merge `server.json` and `packages/invntr-mcp/bin/invntr-mcp.js` through a pull request. Then run `gh workflow run publish-mcp.yml`.
8. **Write the release notes.** Update the GitHub Release with user-facing notes in ASD-STE100 before the generated change list.

Automatic publishing to crates.io (`invntr`, `invntr-registry-core`) and npm (`invntr-mcp`) is prepared in the repository, but remains manual today.
