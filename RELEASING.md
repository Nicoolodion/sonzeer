# Releasing

1. Bump the version everywhere:
   `./scripts/version.sh X.Y.Z` and update `Server/Cargo.toml`.
2. Add a `## [X.Y.Z]` section to `CHANGELOG.md` describing user-visible changes.
   The release workflow extracts this section into the GitHub release body.
3. Regenerate the contract and client schema:
   `cd Server && cargo run -- openapi > docs/openapi.json`
   `cd client && pnpm sync:openapi`
4. Run the checks: server `cargo fmt --check`, `cargo clippy -D warnings`,
   `cargo test`; client `pnpm lint`, `pnpm check`, `pnpm test`, `pnpm build`.
5. Commit, push `main`, and wait for the main workflows to pass.
6. Create an annotated tag whose message is the changelog section, then push it:
   ```bash
   ./scripts/release-notes.sh X.Y.Z > release-notes.md
   git tag -a vX.Y.Z -F release-notes.md
   git push origin vX.Y.Z
   ```
7. The tag runs build the versioned server image and all client artifacts, and
   publish the GitHub release with the changelog body.

Never tag a version whose changelog section is missing: the workflow will fall
back to generated notes, but the curated "what changed" text is the point.
