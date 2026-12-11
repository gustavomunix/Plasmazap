// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <QtCore/QString>
#include <QtQml/QQmlApplicationEngine>

bool wap_install_tray(QQmlApplicationEngine &engine, const QString &appId, const QString &title);

// Updates the unread badge on the installed tray icon; a count of zero
// restores the plain app icon. No-op before wap_install_tray ran.
// C ABI entry for src/desktop/tray.rs: cxx-qt-build 0.8.1 accepts bridge files from one directory only,
// so the tray binding avoids a bridge module. Count is a plain int.
extern "C" void wap_tray_set_unread_c(int count);
// T59: 0 connected, 1 offline (Passive, subtitle cleared), 2 needs attention.
extern "C" void wap_tray_set_connection_c(int state);
