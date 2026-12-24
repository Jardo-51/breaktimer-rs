{
  description = "breaktimer-rs development environment";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      linkedLibs = pkgs: [
        pkgs.alsa-lib
        pkgs.fontconfig
      ];

      # Libraries that the windowing code loads with dlopen. The linker doesn't
      # see them, so they have to be added to the binary's rpath explicitly.
      # The AppImage workflow has its own list of them.
      dlopenedLibs =
        pkgs: with pkgs; [
          libx11
          libxcb
          libxcursor
          libxi
          libxkbcommon
          libxrandr
          libxrender
        ];
    in
    {
      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell (
          {
            packages =
              with pkgs;
              [
                cargo
                rustc
                clippy
                rustfmt
                rust-analyzer
              ]
              ++ lib.optionals stdenv.hostPlatform.isLinux ([ pkg-config ] ++ linkedLibs pkgs);

            # Lets rust-analyzer find the standard library sources.
            RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          }
          // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            # Binaries built in the shell also work when started outside of it,
            # for example at login.
            RUSTFLAGS = "-C link-arg=-Wl,-rpath,${pkgs.lib.makeLibraryPath (dlopenedLibs pkgs)}";
          }
        );
      });
    };
}
