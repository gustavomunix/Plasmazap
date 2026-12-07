# SPDX-License-Identifier: GPL-3.0-or-later
cmake_minimum_required(VERSION 3.28)

# The crate version is the single source of truth (spec §3: app id / binary / name).
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" CARGO_TOML_CONTENT)
string(REGEX MATCH "version = \"([^\"]+)\"" _ "${CARGO_TOML_CONTENT}")
set(WHATSAPP_PLASMA_VERSION "${CMAKE_MATCH_1}")

project(whatsapp-plasma VERSION ${WHATSAPP_PLASMA_VERSION})

find_package(ECM 6.0 REQUIRED NO_MODULE)
set(CMAKE_MODULE_PATH ${ECM_MODULE_PATH})
include(KDEInstallDirs)
include(ECMUninstallTarget)

# Minimum supported platform: KDE Plasma 6.6 LTS (spec §3). Nothing newer
# than these floors may be used, even though the dev shell runs newer Qt/KF6.
find_package(Qt6 6.10.0 REQUIRED COMPONENTS Core Gui Widgets DBus Qml Quick)
find_package(KF6 6.22.0 REQUIRED COMPONENTS QQC2DesktopStyle StatusNotifierItem)
find_package(KF6KirigamiAddons 0.10.0 REQUIRED)

include(ECMFindQmlModule)
ecm_find_qmlmodule(org.kde.kirigami REQUIRED)
ecm_find_qmlmodule(org.kde.kirigamiaddons.formcard REQUIRED)
find_package(Corrosion REQUIRED)

corrosion_import_crate(MANIFEST_PATH Cargo.toml LOCKED)

install(PROGRAMS ${CMAKE_BINARY_DIR}/whatsapp-plasma DESTINATION ${KDE_INSTALL_BINDIR})
install(FILES data/io.github.whatsapp_plasma.WhatsAppPlasma.desktop DESTINATION ${KDE_INSTALL_APPDIR})
install(FILES data/io.github.whatsapp_plasma.WhatsAppPlasma.metainfo.xml DESTINATION ${KDE_INSTALL_METAINFODIR})
install(FILES data/io.github.whatsapp_plasma.WhatsAppPlasma.svg DESTINATION ${KDE_INSTALL_ICONDIR}/hicolor/scalable/apps)

# Packaging: tarball + .deb + .rpm via CPack (spec §5.6; Flatpak stays experimental
# under packaging/flatpak and is not built here).
set(CPACK_GENERATOR "TGZ;DEB;RPM")
set(CPACK_PACKAGE_NAME "whatsapp-plasma")
set(CPACK_PACKAGE_VERSION "${WHATSAPP_PLASMA_VERSION}")
set(CPACK_PACKAGE_VENDOR "WhatsApp-Plasma contributors")
set(CPACK_PACKAGE_CONTACT "WhatsApp-Plasma contributors")
set(CPACK_PACKAGE_DESCRIPTION_SUMMARY "Native WhatsApp client for KDE Plasma")
# Runtime deps for a distro shipping the Plasma 6.6 floor (spec §3); adjust the
# package names when targeting a specific distro release.
set(CPACK_DEBIAN_PACKAGE_DEPENDS "libc6, libqt6core6 (>= 6.10.0), libqt6gui6, libqt6qml6, libkf6i18n6, libkf6coreaddons6, libkf6notifications6, libkf6statusnotifieritem6")
set(CPACK_DEBIAN_PACKAGE_SECTION "net")
set(CPACK_RPM_PACKAGE_SUMMARY "${CPACK_PACKAGE_DESCRIPTION_SUMMARY}")
set(CPACK_RPM_PACKAGE_LICENSE "GPL-3.0-or-later")
set(CPACK_RPM_PACKAGE_REQUIRES "qt6-qtbase >= 6.10.0, kf6-ki18n, kf6-kcoreaddons, kf6-knotifications, kf6-kstatusnotifieritem")
include(CPack)
