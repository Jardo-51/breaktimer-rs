# Agent instructions

## Rust toolchain

Use the stable Rust toolchain from `rustup`:

```sh
cargo build
cargo test
cargo clippy --all-targets
cargo fmt
```

- Don't pin a toolchain version in the repo (e.g. with `rust-toolchain.toml`), so that all projects on a machine can share one toolchain.
- The required system libraries are listed in `README.md`. When a new one is needed, add it there and to the `apt-get install` steps of the workflows in `.github/workflows/`.
