## What changes

<!-- For the user: what LawyerX does now that it did not before. -->

## Why

<!-- The issue it fixes (Fixes #123), or the ShareX behaviour it ports (file / window). -->

## How it was checked

- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `cargo test --workspace --locked` (tests stay headless: no visible windows, input, clipboard or registry)
- [ ] Screenshots of changed windows (`shots_` tests), or not needed
- [ ] Measured before and after, if it touches a hot path

By opening this pull request I agree it is licensed GPL-3.0-or-later (CONTRIBUTING.md).
