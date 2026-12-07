# SPDX-License-Identifier: GPL-3.0-or-later
{
  description = "WhatsApp-Plasma dev shell (system Qt 6 / KF6)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/ddb397fda8b255035d717e1d2b9170f57a8edfc7";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, rust-overlay, ... }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };
      inherit (pkgs) lib qt6 kdePackages;
      # notes "Build environment prerequisites" 1: merged prefix so qmake -query finds qmlcachegen
      qtEnv = qt6.env "qt6-merged" [ qt6.qtdeclarative qt6.qtsvg ];
      toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      qmlPkgs = [
        qt6.qtdeclarative
        kdePackages.kirigami.unwrapped
        kdePackages.kirigami-addons
        kdePackages.qqc2-desktop-style
        kdePackages.ki18n
        kdePackages.knotifications
        kdePackages.kcoreaddons
      ];
      pluginPkgs = [
        qt6.qtbase
        qt6.qtwayland
        qt6.qtsvg
        kdePackages.qqc2-desktop-style
        kdePackages.breeze
        kdePackages.kirigami.unwrapped
      ];
      kf6Libs = with kdePackages; [
        kstatusnotifieritem
        ki18n
        kcoreaddons
        kcrash
        knotifications
      ];
    in
    {
      packages.${system}.default = pkgs.callPackage ./nix/package.nix {
        inherit toolchain qtEnv;
      };

      devShells.${system}.default = pkgs.mkShell {
        packages = [
          toolchain
          pkgs.cmake
          pkgs.pkg-config
          pkgs.lld
          pkgs.corrosion
          pkgs.openssl
          pkgs.sqlite
          pkgs.sqlcipher
          pkgs.libopus
          pkgs.pipewire
          qt6.qtbase
          qt6.qtdeclarative
          qt6.qtwayland
          qt6.qtmultimedia
          qt6.qtsvg
          kdePackages.extra-cmake-modules
          kdePackages.kirigami
          kdePackages.kirigami-addons
          kdePackages.ki18n
          kdePackages.kcoreaddons
          kdePackages.kcrash
          kdePackages.knotifications
          kdePackages.kstatusnotifieritem
          kdePackages.qqc2-desktop-style
          kdePackages.breeze
          kdePackages.breeze-icons
          pkgs.flatpak-builder
          pkgs.appstream
          pkgs.desktop-file-utils
          pkgs.dpkg
          pkgs.rpm
          (pkgs.python3.withPackages (p: [ p.aiohttp p.pyyaml p.tomlkit ]))
        ];

        QML_IMPORT_PATH = lib.makeSearchPath qt6.qtbase.qtQmlPrefix qmlPkgs;
        QML2_IMPORT_PATH = lib.makeSearchPath qt6.qtbase.qtQmlPrefix qmlPkgs;
        QT_PLUGIN_PATH = lib.makeSearchPath qt6.qtbase.qtPluginPrefix pluginPkgs;
        KF6_INCLUDE_DIR = "${kdePackages.kstatusnotifieritem.dev}/include/KF6";
        KF6_LIB_DIR = "${kdePackages.kstatusnotifieritem}/lib";

        PKG_CONFIG_PATH = lib.concatMapStringsSep ":" (p: "${p.dev}/lib/pkgconfig") kf6Libs;
        CMAKE_PREFIX_PATH = lib.concatMapStringsSep ":" (p: "${p.dev}") kf6Libs;

        shellHook = ''
          export QMAKE=${qtEnv}/bin/qmake
          export XDG_DATA_DIRS="${kdePackages.breeze-icons}/share:${pkgs.shared-mime-info}/share''${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
        '';
      };
    };
}
