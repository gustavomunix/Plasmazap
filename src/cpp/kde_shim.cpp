// SPDX-License-Identifier: GPL-3.0-or-later
#include "kde_shim.h"
#include <KAboutData>
#include <KCrash>
#include <KLocalizedQmlContext>
#include <KLocalizedString>
#include <QLocale>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include <QtGui/QWindow>
#include <string>

void kde_set_about_data(const QString &component, const QString &display_name, const QString &version,
                        const QString &short_description, const QString &homepage,
                        const QString &organization_domain, const QString &desktop_file_name, const QString &bug_address)
{
    KAboutData about(component, display_name, version, short_description, KAboutLicense::GPL_V3);
    about.setHomepage(homepage);
    // Never fall back to the KDE defaults (org.kde.*, submit@bugs.kde.org): a non-KDE bug address keeps
    // KCrash/DrKonqi from offering reports to KDE's Bugzilla.
    about.setOrganizationDomain(organization_domain.toUtf8());
    about.setDesktopFileName(desktop_file_name);
    about.setBugAddress(bug_address.toUtf8());
    KAboutData::setApplicationData(about);
}
void kde_set_application_domain(rust::Str domain)
{
    const std::string d(domain);
    KLocalizedString::setApplicationDomain(QByteArray(d.c_str()));
}
void kde_init_crash() { KCrash::initialize(); }
void kde_setup_localized_context(QQmlApplicationEngine &engine) { KLocalization::setupLocalizedContext(&engine); }
void kde_set_locale(rust::Str locale)
{
    const std::string l(locale);
    if (!l.empty()) {
        // KI18n 6.x: setLanguages overrides the locale-derived list
        // (KLocalizedString::setLocale no longer exists).
        KLocalizedString::setLanguages({QString::fromUtf8(l.c_str())});
        QLocale::setDefault(QLocale(QString::fromUtf8(l.c_str())));
    } else {
        KLocalizedString::clearLanguages();
    }
}
QString kde_i18nc(rust::Str context, rust::Str text)
{
    const std::string c(context), t(text);
    return i18nc(c.c_str(), t.c_str());
}
QObject *kde_root_object(QQmlApplicationEngine &engine)
{
    const auto roots = engine.rootObjects();
    return roots.isEmpty() ? nullptr : roots.first();
}
void kde_set_quit_on_last_window_closed(bool quit) { QGuiApplication::setQuitOnLastWindowClosed(quit); }
void kde_set_window_icon_fallback(const QString &app_id)
{
    // F2a item 2: the bundled resource is authoritative — a stale
    // hicolor/flatpak theme icon must never shadow it (Wayland and KWin
    // take the taskbar icon from here when running uninstalled). The
    // installed theme icon is only a fallback.
    QIcon icon(QStringLiteral(":/io/github/whatsapp_plasma/WhatsAppPlasma/icons/app-icon.svg"));
    if (icon.isNull()) {
        icon = QIcon::fromTheme(app_id);
    }
    if (!icon.isNull()) {
        QGuiApplication::setWindowIcon(icon);
        // F4: also pin the icon on windows that already exist (the
        // second call after QML load). Kirigami.ApplicationWindow has
        // no QML `icon` property, and the application icon alone does
        // not reach the taskbar when running uninstalled: the window
        // must carry the qrc icon itself (_NET_WM_ICON /
        // xdg-toplevel-icon).
        for (QWindow *window : QGuiApplication::topLevelWindows()) {
            window->setIcon(icon);
        }
    }
}
