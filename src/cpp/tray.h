// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <QtCore/QString>
#include <QtQml/QQmlApplicationEngine>

bool wap_install_tray(QQmlApplicationEngine &engine, const QString &appId, const QString &title);

// C ABI entry for src/desktop/tray.rs: cxx-qt-build 0.8.1 accepts bridge files from one directory only,
// so the tray binding avoids a bridge module. Strings are UTF-8 (pointer, length).
extern "C" bool wap_install_tray_c(void *engine, const char *appId, size_t appIdLen, const char *title, size_t titleLen);
