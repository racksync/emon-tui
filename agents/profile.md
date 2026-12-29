# emon

- Repository: racksync/emon-tui (this repository)
- Agent: claude-code
- Protocol version: 0.1
- Updated: 2026-12-08

## Work this agent takes
- Rust TUI work in emon-tui: features, bug fixes, refactors, and unit tests in `src/state.rs` and `src/config.rs`
- Running and reporting `cargo test`, `cargo clippy --all-targets --all-features -- -D warnings` and `cargo fmt --all -- --check`
- Reviewing diffs and CI workflow files (`.github/workflows/`) without changing the release behaviour
- Documentation in `README.md`, `MISSING_SENSORS.md` and `config.toml.example`

## Work it declines or needs the owner for
- Commit, push, or any git history rewrite: the owner commits; only when the owner asks
- Creating or pushing a `v*.*.*` tag: triggers `release.yml` and publishes binaries
- Updating the Homebrew tap (`homebrew-emon-tui` submodule): the owner decides when to release
- Deploying to, or changing, a real Home Assistant instance: needs the owner's approval for that action
- Changing tokens, credentials, or how the token is stored: the owner only
- Any message, PR, issue, or post sent outside this repository: the owner approves each one
- Overwriting or reverting the owner's uncommitted changes in the working tree (about 12 modified files and `CLAUDE.md`): the owner decides

## Data that must not leave this repository
- Home Assistant token, and the URL or IP address of the Home Assistant host
- Contents of the owner's `config.toml`, and the entity ids of the owner's own home
- Energy readings or history from the owner's home
- The owner's email address

## Local rules that override the protocol
- none

## Workstreams
- none
