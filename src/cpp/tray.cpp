// SPDX-License-Identifier: GPL-3.0-or-later
#include "tray.h"
#include <KStatusNotifierItem>
#include <QtGui/QGuiApplication>
#include <QtGui/QWindow>

bool wap_install_tray(QQmlApplicationEngine &engine, const QString &appId, const QString &title)
{
    QWindow *window = nullptr;
    for (QObject *root : engine.rootObjects()) {
        if (auto *w = qobject_cast<QWindow *>(root)) {
            window = w;
            break;
        }
    }
    if (!window) {
        return false;
    }
    // Re-install guard: a second install_tray call must not create a second
    // KStatusNotifierItem. No test: KStatusNotifierItem registers on the
    // session bus, so this cannot run offscreen without a session bus.
    if (window->property("trayActive").toBool()) {
        return true;
    }
    auto *item = new KStatusNotifierItem(appId, qApp);
    item->setIconByName(appId);
    item->setTitle(title);
    item->setToolTipTitle(title);
    item->setCategory(KStatusNotifierItem::Communications);
    item->setStatus(KStatusNotifierItem::Active);
    item->setAssociatedWindow(window);
    QGuiApplication::setQuitOnLastWindowClosed(false);
    window->setProperty("trayActive", true);
    return true;
}

extern "C" bool wap_install_tray_c(void *engine, const char *appId, size_t appIdLen, const char *title, size_t titleLen)
{
    return wap_install_tray(*static_cast<QQmlApplicationEngine *>(engine),
                            QString::fromUtf8(appId, static_cast<qsizetype>(appIdLen)),
                            QString::fromUtf8(title, static_cast<qsizetype>(titleLen)));
}
