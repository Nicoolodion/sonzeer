# Agent notes

## Releases

- Every release must add a `## [x.y.z]` section to `CHANGELOG.md` before
  tagging. Describe user-visible changes, not just commit subjects.
- The version in `client/package.json`, both client Cargo manifests,
  `tauri.conf.json`, and `Server/Cargo.toml` must match.
- Use `scripts/release-notes.sh <version>` to produce the release body and the
  annotated tag message. The client workflow also extracts the same section
  into the GitHub release automatically.
- Follow `RELEASING.md` for the full checklist.
