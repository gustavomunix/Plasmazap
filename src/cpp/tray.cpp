// SPDX-License-Identifier: GPL-3.0-or-later
#include "tray.h"
#include <KLocalizedString>
#include <KStatusNotifierItem>
#include <QAction>
#include <QMenu>
#include <QtCore/QCoreApplication>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include <QtGui/QPainter>
#include <QtGui/QPixmap>
#include <QtGui/QWindow>

// Single-window app: one installed item, remembered for the unread badge.
namespace {
KStatusNotifierItem *s_item = nullptr;
QString s_appId;
int s_unread = 0;
int s_connection = 0; // T59: 0 connected, 1 offline, 2 needs attention
QAction *s_toggle = nullptr;

QIcon base_app_icon()
{
    // F2a item 2: same preference as the window icon — the bundled qrc
    // icon wins, the theme icon is only a fallback.
    QIcon icon(QStringLiteral(":/io/github/whatsapp_plasma/WhatsAppPlasma/icons/app-icon.svg"));
    if (icon.isNull()) {
        icon = QIcon::fromTheme(s_appId);
    }
    return icon;
}

void refresh_icon()
{
    if (!s_item) {
        return;
    }
    // T59: connection state first — offline hides the item (Passive)
    // and clears the subtitle (shown=0); attention uses the SNI
    // NeedsAttention status so the shell pulses the icon.
    if (s_connection == 1) {
        s_item->setStatus(KStatusNotifierItem::Passive);
        s_item->setToolTipSubTitle(QString());
        return;
    }
    s_item->setStatus(s_connection == 2 ? KStatusNotifierItem::NeedsAttention : KStatusNotifierItem::Active);
    if (s_unread <= 0) {
        // F4: the qrc-first base icon always wins; a theme icon exists
        // on most systems (stale installed copies included) and must
        // never shadow the bundled design by name.
        if (!base_app_icon().isNull()) {
            s_item->setIconByPixmap(base_app_icon().pixmap(64, 64));
        } else {
            s_item->setIconByName(s_appId);
        }
        s_item->setToolTipSubTitle(QString());
        return;
    }
    // Badge: app icon with a count pill bottom-right. The QML Notification
    // API exposes no pixmap (docs check, Task 14: iconName only), so the
    // badge is composed here onto the icon pixmap instead.
    QPixmap pm = base_app_icon().pixmap(64, 64);
    if (pm.isNull()) {
        pm = QPixmap(64, 64);
        pm.fill(Qt::transparent);
    }
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    const QString label = s_unread > 99 ? QStringLiteral("99+") : QString::number(s_unread);
    QFont f = p.font();
    f.setBold(true);
    p.setFont(f);
    const int pad = 6;
    const QRect bounds = p.boundingRect(pm.rect(), Qt::AlignLeft, label);
    const QSize pill(bounds.width() + pad * 2, bounds.height() + pad);
    const QPoint origin(pm.width() - pill.width(), pm.height() - pill.height());
    p.setPen(Qt::NoPen);
    p.setBrush(QColor(0xDA, 0x44, 0x53)); // Kirigami negative red is QML-only; match it here.
    p.drawRoundedRect(QRect(origin, pill), pill.height() / 2, pill.height() / 2);
    p.setPen(Qt::white);
    p.drawText(QRect(origin, pill), Qt::AlignCenter, label);
    p.end();
    s_item->setIconByPixmap(pm);
    s_item->setToolTipSubTitle(
        i18ncp("@info:tooltip", "%1 unread message", "%1 unread messages", s_unread));
}
} // namespace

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
    // base_app_icon() reads s_appId for its theme fallback, so publish
    // it before the first icon is painted (F4).
    s_appId = appId;
    auto *item = new KStatusNotifierItem(appId, qApp);
    if (!base_app_icon().isNull()) {
        item->setIconByPixmap(base_app_icon().pixmap(64, 64));
    } else {
        item->setIconByName(appId);
    }
    item->setTitle(title);
    item->setToolTipTitle(title);
    item->setCategory(KStatusNotifierItem::Communications);
    item->setStatus(KStatusNotifierItem::Active);
    item->setAssociatedWindow(window);
    // Show/Hide on activate: left-click toggles the window instead of only
    // raising it.
    QObject::connect(
        item, &KStatusNotifierItem::activateRequested, window,
        [window](bool /*active*/, const QPoint & /*pos*/) {
            window->setVisible(!window->isVisible());
        });
    // Context menu: Show/Hide toggle + Quit. Quitting happens only here (or
    // the in-app menu): closing the window hides to the tray while active
    // (Main.qml onClosing). The menu lives for the process lifetime, like the
    // tray item itself.
    auto *menu = new QMenu();
    s_toggle = menu->addAction(QString());
    QObject::connect(s_toggle, &QAction::triggered, window, [window]() {
        window->setVisible(!window->isVisible());
    });
    QObject::connect(menu, &QMenu::aboutToShow, window, [window]() {
        if (s_toggle) {
            s_toggle->setText(window->isVisible()
                ? i18nc("@action:tray", "Hide Plasmazap")
                : i18nc("@action:tray", "Show Plasmazap"));
        }
    });
    menu->addSeparator();
    QAction *quit = menu->addAction(i18nc("@action:tray", "Quit"));
    QObject::connect(quit, &QAction::triggered, qApp, &QCoreApplication::quit);
    item->setContextMenu(menu);
    QGuiApplication::setQuitOnLastWindowClosed(false);
    s_item = item;
    refresh_icon();
    window->setProperty("trayActive", true);
    return true;
}

extern "C" void wap_tray_set_connection_c(int state)
{
    s_connection = state;
    refresh_icon();
}

extern "C" void wap_tray_set_unread_c(int count)
{
    s_unread = count < 0 ? 0 : count;
    refresh_icon();
}

extern "C" bool wap_install_tray_c(void *engine, const char *appId, size_t appIdLen, const char *title, size_t titleLen)
{
    return wap_install_tray(*static_cast<QQmlApplicationEngine *>(engine),
                            QString::fromUtf8(appId, static_cast<qsizetype>(appIdLen)),
                            QString::fromUtf8(title, static_cast<qsizetype>(titleLen)));
}
