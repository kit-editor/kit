# Agents

- This repo has no Jira. Commit messages need no Jira key; write a plain summary line.
- Install the app with `scripts/install.sh --t3 trae` (builds `Kit.app`, copies it to `/Applications`, writes the `kit` and `trae` shims).
- `cargo test --workspace --exclude kotlin-grammar-check`; that crate needs `--features` to build.
- User data lives in `~/Library/Application Support/Kit/`. Set `KIT_SETTINGS=<dir>/settings.json` to test against a scratch data dir instead.
- `KIT_T3=<path>` replaces the `t3` CLI that sends review notes to T3 threads; point it at a stub so a test does not message a real thread.
- UI text is English, through `t("…")` or `tf!("…", name = value)`; add its Dutch to `crates/kit-app/src/i18n.rs`. A test fails on a missing or unused entry.
