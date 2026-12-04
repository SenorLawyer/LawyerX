# Contributing to LawyerX

Thanks for helping. LawyerX is a Rust port of ShareX: the goal is ShareX's behaviour, one window and
one setting at a time, and faster. Bug reports, ports of what is still missing, fixes and
measurements are all welcome.

## Before you start

- **Bugs and ideas:** open an [issue](https://github.com/SenorLawyer/LawyerX/issues/new/choose) first,
  so work is not done twice. Small fixes (typos, an obvious bug) can go straight to a pull request.
- **Security problems** are not issues: see [SECURITY.md](SECURITY.md).
- What is done and what is missing: [docs/roadmap.md](docs/roadmap.md) and [docs/parity.md](docs/parity.md).

## Setting up

You need Windows 10 1903+ (x64), [rustup](https://rustup.rs) and Git. The toolchain is pinned in
`rust-toolchain.toml`; rustup installs it on the first build.

```powershell
git clone https://github.com/SenorLawyer/LawyerX
cd LawyerX
cargo build
.\tools\dev.ps1 start      # a development build, kept out of your way (own settings, one monitor)
```

Debug builds refuse to start without `tools\dev.ps1`'s settings, so they never touch your real
settings, hotkeys or screens. `.\tools\dev.ps1` lists its commands.

For porting, ShareX's source is the reference. Check it out next to the code (it is git-ignored):

```powershell
git remote add upstream https://github.com/ShareX/ShareX
git fetch upstream
git worktree add --detach reference/sharex upstream/master
```

## Making a change

1. Branch from `main`.
2. Keep to what the change is about; one concern per pull request.
3. **Port, don't invent.** Behaviour, wording, defaults and layout follow ShareX. Name the ShareX
   source a piece of code follows in its doc comment (`ShareX's TaskHelpers.CheckFFmpeg`,
   `SRO:85-338`), and keep its strings. Where LawyerX deliberately differs, say why in a comment and,
   for anything significant, in [docs/decisions.md](docs/decisions.md).
4. **Tests run headless.** No test may open a visible window, move the pointer, press keys, write the
   clipboard or the registry, or use the real settings. Tests that need a screen, a GPU or a device
   are `#[ignore]`d. GPU tests use the software (WARP) device when there is no GPU.
   Screenshots of windows for review are made headlessly:
   `$env:LAWYERX_TEST_OUT="out\"; cargo test -p lawyerx shots_ -- --ignored`.
5. **Speed is a feature.** If a change touches a hot path (the hotkey to overlay, the release to the
   clipboard, saving, start-up), measure it before and after ([docs/benchmarks.md](docs/benchmarks.md)).
6. Run what CI runs:

   ```powershell
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   cargo deny check            # cargo install cargo-deny
   ```

## Pull requests

- Write the title as what changes for the user ("Image editor: Resize canvas").
- Describe what you changed, why, and how you checked it (tests, screenshots, measurements).
- The required checks must pass: *Clippy and tests*, *Dependencies*, *Workflows* and CodeQL.
- Conversations must be resolved before merging. Pull requests are squash-merged.
- Dependencies: add one only when it clearly pays for itself, and check its licence fits
  (`deny.toml`).

## Style

- Rust 2021; clippy with `-D warnings`. The code is not `cargo fmt`-formatted; follow the file you are in.
- Comments say *why*, in plain English, and stay true when the code changes.
- User-visible text follows ShareX's wording; LawyerX's own text is plain and short.

## Licence

LawyerX is GPL-3.0-or-later. By contributing you agree that your contribution is licensed the same
way. Do not add code or assets whose licence does not allow that.
