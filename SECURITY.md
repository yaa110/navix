# Security Policy

## Supported versions

Zepix is under active development. Security fixes are applied to the latest code on the default branch. If you are using a fork or pinned commit, please verify whether the issue reproduces on current `main`.

## Reporting a vulnerability

Please do **not** open a public issue for suspected security vulnerabilities.

Instead, report the issue privately to the maintainers with:

- A clear description of the vulnerability and affected component(s).
- Reproduction steps or a proof of concept (if available).
- Impact assessment (crash, memory exhaustion, data exposure, command execution risk, etc.).
- Platform details (OS, version, GPU/backend, Rust toolchain, Zepix commit/tag).
- Any suggested mitigations.

If private maintainer contact channels are not yet published for this repository, open a minimal issue asking for a secure reporting channel **without** disclosing exploit details.

## Scope notes

Zepix is a terminal emulator. Relevant security considerations include, but are not limited to:

- **Untrusted terminal input:** escape sequences (CSI/OSC/DCS/APC), control characters, and malformed protocol payloads from programs running in the PTY.
- **Local configuration:** YAML config/theme/keymap manifests loaded from disk.
- **Shell integration:** startup scripts and environment variables injected for shell UX features.
- **Resource exhaustion:** oversized payloads, unbounded buffering, or expensive parsing/rendering paths.
- **Process execution:** PTY spawn/exec behavior and environment handling.

## Disclosure

After a report is validated, maintainers should coordinate a fix, verify it with tests where practical, and publish remediation guidance. Please allow reasonable time for investigation and patching before public disclosure.
