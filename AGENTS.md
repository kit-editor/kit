# Agents

- This repo has no Jira. Commit messages need no Jira key; write a plain summary line.
- Install the app with `KIT_UPDATE_TEAM_ID=4R5Q756T2M scripts/install.sh --t3 trae` (builds `Kit.app`, copies it to `/Applications`, writes the `kit` and `trae` shims, and preserves the trusted update signing team).
- Develop with `scripts/dev.sh [path]` (or the `scripts/kit` alias). It rebuilds and opens `target/debug/Kit Dev.app`, with independent data in `~/Library/Application Support/Kit Dev/`, no updater or production socket, and a stub T3 CLI by default. Quit Kit Dev before rebuilding; do not reinstall or version-bump the production app for ordinary development.
- `cargo test --workspace --exclude kotlin-grammar-check`; that crate needs `--features` to build.
- User data lives in `~/Library/Application Support/Kit/`. Set `KIT_SETTINGS=<dir>/settings.json` to test against a scratch data dir instead.
- `KIT_T3=<path>` replaces the `t3` CLI that sends review notes to T3 threads; point it at a stub so a test does not message a real thread.
- UI text is English, through `t("…")` or `tf!("…", name = value)`; add its Dutch to `crates/kit-app/src/i18n.rs`. A test fails on a missing or unused entry.

## Versions and releases

- Do not increment the workspace version for ordinary features, fixes, commits, pushes, or local installations. Only change it when an actual release is explicitly requested.
- For a release, increment `[workspace.package].version` in the root `Cargo.toml` using semantic versioning (normally the patch version, e.g. `0.1.1` → `0.1.2`). All workspace crates inherit this version. Update `Cargo.lock` with `cargo check -p kit-app` and run `cargo test --locked --workspace --exclude kotlin-grammar-check`.
- Commit the version and lockfile to `main`, push `main`, then create an annotated Git **tag** `vX.Y.Z` at that commit, matching the Cargo version exactly, and push that tag. Never create a release branch named `vX.Y.Z` or move an existing published tag.
- GitHub Actions builds, signs, notarizes and publishes releases only when a stable version tag is pushed. Ordinary pushes to `main` do not trigger a build or release. The workflow can also be started manually to obtain build artifacts.
- GitHub Actions builds only macOS Apple Silicon (`arm64`); do not add Intel (`x86_64`) release builds.
- Publish both the signed, notarized `Kit-macos-arm64.dmg` for first-time installation and the signed, notarized `Kit-macos-arm64.zip` for in-app updates. The GitHub repository may remain public.
