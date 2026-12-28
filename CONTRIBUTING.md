# Contributing

## Code rules

- Shaders must be branchless.
- `mod.rs` files are not allowed. Declare modules explicitly inside the relevant crate's `lib.rs`.
- Do not use `crate::...` paths inline in code. Import the required items with `use` instead.

## Pull requests and AI assistance

AI-generated pull requests are accepted only if the person opening the PR can explain every line of the changes, the purpose of the work, and the decisions made. The human contributor is responsible for the PR and must be the only author of its commits. Do not add agent `Co-Authored-By` trailers to commit messages.
