# Contributing

## Code rules

- Shaders must be branchless.
- `mod.rs` files are not allowed. Declare modules explicitly inside the relevant crate's `lib.rs`.
- Do not use `crate::...` paths inline in code. Import the required items with `use` instead.
- Never introduce a new external dependency related to terminal internals.
- Never add a new embedded font to the binary.
- Do not introduce backdoors, advertisements, or malicious code.

## Issues and design changes

- Any new feature or design change must first be discussed in an issue. Do not begin implementation before receiving confirmation from the maintainers.
- When reporting a rendering or UI issue, providing a screenshot of the issue is very helpful.

## Pull requests and AI assistance

- Always open small to medium pull requests. Large pull requests are rarely required and harder to review.
- Do not bump or change crate or subcrate versions in pull requests. Version bumps are managed by maintainers during releases.
- Do not open pull requests solely to update dependencies or fix a typo.
- AI-generated pull requests are accepted only if the person opening the PR can explain every line of the changes, the purpose of the work, and the decisions made. The human contributor is responsible for the PR and must be the only author of its commits. Do not add agent `Co-Authored-By` trailers to commit messages.
- All pull requests are reviewed by maintainers. Reviews may take a long time, so please be patient.

## Project policies

- Do not add a new license or change the existing license.
- Contributing does not grant additional rights to contributors. All contributions are made under the project's existing license and remain freely and openly available.
- Contributions cannot be removed from git history once merged.
