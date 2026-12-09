{
  description = "memeity-web: self-hosted meme library";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            pkg-config
            openssl # ort-sys downloads ONNX Runtime at build time (OCR)
            sqlite
            nodejs_22
          ];
        };

        # M0 spikes (docs/spikes.md): OCR engines and measurement tools.
        spike = pkgs.mkShell {
          inputsFrom = [ self.devShells.${pkgs.stdenv.hostPlatform.system}.default ];
          packages = with pkgs; [
            ocrs
            time
            (python3.withPackages (ps: [ ps.pillow ]))
          ];
        };
      });
    };
}
