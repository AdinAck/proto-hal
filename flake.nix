{
  description = "proto-hal development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, rust-overlay, ... }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];

      shell =
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system}.extend rust-overlay.overlays.default;

          rust = pkgs.rust-bin.stable."1.101.0".default.override {
            extensions = [
              "llvm-tools"
              "rust-analyzer"
              "rust-src"
            ];
            targets = [ "thumbv7em-none-eabihf" ];
          };
        in
        {
          default = pkgs.mkShell {
            packages = [
              rust
              pkgs.cargo-binutils
            ];
          };
        };
    in
    {
      devShells = nixpkgs.lib.genAttrs systems shell;
    };
}
