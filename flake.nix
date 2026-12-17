{
  description = "Ardia browser and CLI for Linux";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      package =
        pin:
        pkgs.callPackage ./nix/package.nix {
          release = builtins.fromJSON (builtins.readFile pin);
        };
      ardia = package ./nix/stable.json;
      nightly = package ./nix/nightly.json;
      app = pkg: {
        type = "app";
        program = nixpkgs.lib.getExe pkg;
        inherit (pkg) meta;
      };
    in
    {
      packages.${system} = {
        inherit ardia nightly;
        default = ardia;
      };

      apps.${system} = {
        default = app ardia;
        nightly = app nightly;
      };

      checks.${system} = { inherit ardia nightly; };
      formatter.${system} = pkgs.nixfmt;
    };
}
