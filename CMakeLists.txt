# SPDX-License-Identifier: GPL-3.0-or-later
cmake_minimum_required(VERSION 3.28)

# The crate version is the single source of truth (spec §3: app id / binary / name).
# Anchored to the [package] section so dependency versions below never match.
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" CARGO_TOML_CONTENT)
string(REGEX MATCH "\\[package\\][^\\[]*\nversion = \"([^\"]+)\"" _ "${CARGO_TOML_CONTENT}")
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
install(FILES data/io.github.whatsapp_plasma.WhatsAppPlasma-light.svg DESTINATION ${KDE_INSTALL_ICONDIR}/hicolor/scalable/apps)
install(FILES data/io.github.whatsapp_plasma.WhatsAppPlasma.notifyrc DESTINATION ${KDE_INSTALL_KNOTIFYRCDIR})

# T58/W18: ship the pt_BR catalog (domain = BIN_NAME "whatsapp-plasma",
# matching KLocalizedString::setApplicationDomain in src/main.rs).
find_program(WHATSAPP_PLASMA_MSGFMT msgfmt)
if(WHATSAPP_PLASMA_MSGFMT)
    add_custom_command(
        OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/whatsapp-plasma.mo
        COMMAND ${WHATSAPP_PLASMA_MSGFMT} --check -o ${CMAKE_CURRENT_BINARY_DIR}/whatsapp-plasma.mo ${CMAKE_CURRENT_SOURCE_DIR}/po/pt_BR.po
        DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/po/pt_BR.po
        COMMENT "Compiling po/pt_BR.po (whatsapp-plasma domain)"
    )
    add_custom_target(whatsapp-plasma-pt_BR ALL DEPENDS ${CMAKE_CURRENT_BINARY_DIR}/whatsapp-plasma.mo)
    install(FILES ${CMAKE_CURRENT_BINARY_DIR}/whatsapp-plasma.mo DESTINATION ${KDE_INSTALL_LOCALEDIR}/pt_BR/LC_MESSAGES RENAME whatsapp-plasma.mo)
endif()

# Packaging: tarball + .deb + .rpm via CPack (spec §5.6; Flatpak stays experimental
# under packaging/flatpak and is not built here).
set(CPACK_GENERATOR "TGZ;DEB;RPM")
set(CPACK_PACKAGE_NAME "whatsapp-plasma")
set(CPACK_PACKAGE_VERSION "${WHATSAPP_PLASMA_VERSION}")
set(CPACK_PACKAGE_VENDOR "WhatsApp-Plasma contributors")
set(CPACK_PACKAGE_CONTACT "WhatsApp-Plasma contributors")
set(CPACK_PACKAGE_DESCRIPTION_SUMMARY "Native WhatsApp client for KDE Plasma")
# Runtime deps for a distro shipping the Plasma 6.6 floor (spec §3).
# Debian/Ubuntu names verified against packages.debian.org (sid) and Launchpad
# (Ubuntu resolute, source kf6-qqc2-desktop-style 6.22.0): Kirigami ships as
# qml6-module-org-kde-kirigami, the FormCard module as
# qml6-module-org-kde-kirigamiaddons-formcard, the KF6 QQC2 desktop style QML
# module as qml6-module-org-kde-desktop, and the notifications QML module as
# qml6-module-org-kde-notifications. KStatusNotifierItem ships no separate QML
# module on Debian/Ubuntu (C++ lib libkf6statusnotifieritem6 only); KCrash is
# likewise a C++ lib (libkf6crash6). Ubuntu inherits these names from Debian
# but exact availability varies by release, so adjust when targeting a
# specific release.
# Fedora names follow the kf6-* / qt6-* convention (cf. upstream `dnf install
# kf6-qqc2-desktop-style kf6-kirigami-addons` recipes and Fedora package
# announcements for kf6-kirigami-addons); whether QML files ship in the base
# kf6-knotifications package or a subpackage varies by Fedora release.
# kirigami-addons uses its own 0.x/1.x versioning, hence the 0.10.0 floor.
set(CPACK_DEBIAN_PACKAGE_DEPENDS "libc6, libqt6core6 (>= 6.10.0), libqt6gui6 (>= 6.10.0), libqt6qml6 (>= 6.10.0), qml6-module-org-kde-kirigami (>= 6.22.0), qml6-module-org-kde-kirigamiaddons-formcard (>= 0.10.0), qml6-module-org-kde-desktop (>= 6.22.0), qml6-module-org-kde-notifications (>= 6.22.0), libkf6i18n6 (>= 6.22.0), libkf6coreaddons6 (>= 6.22.0), libkf6crash6 (>= 6.22.0), libkf6notifications6 (>= 6.22.0), libkf6statusnotifieritem6 (>= 6.22.0)")
set(CPACK_DEBIAN_PACKAGE_SECTION "net")
set(CPACK_RPM_PACKAGE_SUMMARY "${CPACK_PACKAGE_DESCRIPTION_SUMMARY}")
set(CPACK_RPM_PACKAGE_LICENSE "GPL-3.0-or-later")
set(CPACK_RPM_PACKAGE_REQUIRES "qt6-qtbase >= 6.10.0, qt6-qtdeclarative >= 6.10.0, kf6-kirigami >= 6.22.0, kf6-kirigami-addons >= 0.10.0, kf6-qqc2-desktop-style >= 6.22.0, kf6-ki18n >= 6.22.0, kf6-kcoreaddons >= 6.22.0, kf6-kcrash >= 6.22.0, kf6-knotifications >= 6.22.0, kf6-kstatusnotifieritem >= 6.22.0")
include(CPack)
