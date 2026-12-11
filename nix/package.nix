# SPDX-License-Identifier: GPL-3.0-or-later
# Nix package for WhatsApp-Plasma (spec §5.6): builds the crate with the pinned
# rust-overlay toolchain (rust 1.100) through the Corrosion CMake install from
# CMakeLists.txt, wrapped with wrapQtAppsHook so the Kirigami/KF6 QML modules
# and Qt plugins resolve at runtime.
{ lib
, stdenv
, cmake
, kdePackages
, corrosion
, pkg-config
, gettext
, perl
, lld
, qt6
, openssl
, sqlite
, sqlcipher
, libopus
, pipewire
, rustPlatform
, toolchain
, qtEnv
}:
stdenv.mkDerivation (finalAttrs: {
  pname = "whatsapp-plasma";
  version = (lib.importTOML ../Cargo.toml).package.version;

  src = lib.fileset.toSource {
    root = ./..;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../build.rs
      ../CMakeLists.txt
      ../src
      ../data
      ../po
    ];
  };

  # Vendored cargo deps (crates.io + the whatsapp-rust git dep), fixed-output
  # so the Corrosion cargo build below runs fully offline.
  cargoDeps = rustPlatform.fetchCargoVendor {
    inherit (finalAttrs) src;
    hash = "sha256-Ro/DgUiLHnaHLVPXxWFv4cKqeyi2jQrvPT7DsCSwKPA=";
  };

  nativeBuildInputs = [
    toolchain
    cmake
    kdePackages.extra-cmake-modules
    corrosion
    pkg-config
    gettext
    perl
    lld
    kdePackages.wrapQtAppsHook
    rustPlatform.cargoSetupHook
  ];

  # cargoSetupHook would export "use system libs" vars (preConfigure hook);
  # two of them would break this crate, so opt out of all of them:
  # - LIBSQLITE3_SYS_USE_PKG_CONFIG=1 would link plain system sqlite and
  #   silently drop SQLCipher (spec anti-goal: unencrypted data at rest);
  #   openssl-sys still finds system openssl through its own default probe,
  #   so the build matches the verified dev-shell build exactly.
  # - AWS_LC_SYS_USE_SYSTEM=1 demands a system AWS-LC install that is absent;
  #   unset, the vendored source builds like in the dev shell (notes §H).
  dontCargoUseSystemLibs = true;

  # qtbase's setup hook unconditionally overwrites QMAKE with the bare qtbase
  # qmake, whose -query paths miss qmlcachegen (it lives in qtdeclarative);
  # point back at the merged prefix. Same reason the dev shell sets QMAKE in
  # its shellHook instead of as an attribute (notes §A.1).
  preConfigure = ''
    export QMAKE="${qtEnv}/bin/qmake"
  '';

  buildInputs = [
    qt6.qtbase
    qt6.qtdeclarative
    qt6.qtsvg
    qt6.qtwayland
    qt6.qtmultimedia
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
    openssl
    sqlite
    sqlcipher
    libopus
    pipewire
  ];

  # build.rs queries qmake for Qt header paths; it must see the merged Qt
  # prefix (qmlcachegen lives in qtdeclarative), same as the dev shell.
  QMAKE = "${qtEnv}/bin/qmake";

  cmakeFlags = [
    "-DCMAKE_BUILD_TYPE=Release"
  ];

  # The rust-overlay toolchain is vanilla (no nix rpath handling like
  # nixpkgs' rustc wrapper), and Corrosion drives plain `cargo rustc`, so the
  # link records no RUNPATH; bake the dep lib dirs in (harmless for the
  # build scripts and host tools, which ignore rpath). Without this the
  # installed binary finds neither Qt/KF6 nor libstdc++ outside a dev shell.
  RUSTFLAGS = let
    rpathLibs = finalAttrs.buildInputs ++ [ stdenv.cc.cc ];
  in "-C link-args=-Wl,-rpath,${lib.makeLibraryPath rpathLibs}";

  meta = {
    description = "Native WhatsApp client for KDE Plasma";
    homepage = "https://github.com/whatsapp-plasma/WhatsApp-Plasma";
    license = lib.licenses.gpl3Plus;
    platforms = [ "x86_64-linux" ];
    mainProgram = "whatsapp-plasma";
  };
})
