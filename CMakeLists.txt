# SPDX-License-Identifier: GPL-3.0-or-later
cmake_minimum_required(VERSION 3.28)

project(whatsapp-plasma)

find_package(ECM 6.0 REQUIRED NO_MODULE)
set(CMAKE_MODULE_PATH ${ECM_MODULE_PATH})
include(KDEInstallDirs)
include(ECMUninstallTarget)

include(ECMFindQmlModule)
ecm_find_qmlmodule(org.kde.kirigami REQUIRED)
ecm_find_qmlmodule(org.kde.kirigamiaddons.formcard REQUIRED)
find_package(KF6 REQUIRED COMPONENTS QQC2DesktopStyle StatusNotifierItem)
find_package(Corrosion REQUIRED)

corrosion_import_crate(MANIFEST_PATH Cargo.toml LOCKED)

install(PROGRAMS ${CMAKE_BINARY_DIR}/whatsapp-plasma DESTINATION ${KDE_INSTALL_BINDIR})
install(FILES data/io.github.whatsapp_plasma.WhatsAppPlasma.desktop DESTINATION ${KDE_INSTALL_APPDIR})
install(FILES data/io.github.whatsapp_plasma.WhatsAppPlasma.metainfo.xml DESTINATION ${KDE_INSTALL_METAINFODIR})
install(FILES data/io.github.whatsapp_plasma.WhatsAppPlasma.svg DESTINATION ${KDE_INSTALL_FULL_ICONDIR}/hicolor/scalable/apps)
