# Security policy

## Supported versions

Only the latest release and the latest development build get security fixes. LawyerX updates
itself (Application settings > General > Automatically check for updates), so please stay current.

## Reporting a vulnerability

**Please do not open a public issue.** Report it privately through GitHub:
[Security > Report a vulnerability](https://github.com/SenorLawyer/LawyerX/security/advisories/new).

Include what an attacker can do, the LawyerX version (About), Windows version, and steps or a proof of
concept. You will get an answer within a week. Fixes are released as soon as they are ready, with a
GitHub security advisory crediting you unless you prefer otherwise.

## In scope

- The updater: anything that makes LawyerX run or install code that is not a release built by this
  repository's CI.
- Custom uploaders (`.sxcu`) and their parsing: requests or files they can make LawyerX send or write
  beyond what the uploader says.
- Settings, history and backup files (`.sxb`) that make LawyerX run code or leak data when opened.
- Leaks of captures, clipboard contents, passwords (the proxy password is kept with Windows' DPAPI) or
  upload results to anywhere you did not choose.
- The command line and the control channel between `lawyerx.exe` processes.

## Out of scope

- What you upload to a service you configured: that service's handling of it.
- Programs run by an action you configured in Task settings > Actions.
- Attacks that need administrator rights or physical access to an unlocked session.

## How releases are protected

- Packages are built only by GitHub Actions from this repository (`.github/workflows`), with every
  action pinned to a commit.
- Each package is listed in the release's `SHA256SUMS.txt`, and the updater refuses a download that
  does not match it. Each also has a build provenance attestation:
  `gh attestation verify <zip> -R SenorLawyer/LawyerX`.
- Dependencies are checked for advisories and licences on every change (`cargo deny`), code is
  scanned with CodeQL, and Dependabot proposes updates.
