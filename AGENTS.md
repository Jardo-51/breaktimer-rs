# Agent instructions

## Rust toolchain

The Rust toolchain is provided by the Nix flake in this repo (`flake.nix`). Always run Rust commands (`cargo`, `rustc`, `rustfmt`, `rust-analyzer`, etc.) through its dev shell:

```sh
nix develop --command cargo build
nix develop --command cargo test
nix develop --command cargo clippy
nix develop --command cargo fmt
```

- Do not install or use a toolchain from elsewhere (`rustup`, system packages, etc.).
- The only exception is the AppImage workflow (`.github/workflows/appimage.yml`). It uses the toolchain and the system libraries of the GitHub runner, because binaries built in the dev shell refer to libraries in the Nix store and don't run on other systems.
- If a tool or system library is missing, add it to `packages` in `flake.nix` instead of installing it globally.
- Nix ignores files that git doesn't track. After creating a file that the flake uses, run `git add -N <file>`.
- Commit `flake.lock` together with any `flake.nix` change that affects it. Run `nix flake update` only when a toolchain or dependency upgrade is intended.
