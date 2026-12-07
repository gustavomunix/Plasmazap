// SPDX-License-Identifier: GPL-3.0-or-later
#include "kde_shim.h"
#include <KAboutData>
#include <KCrash>
#include <KLocalizedQmlContext>
#include <KLocalizedString>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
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
    // Installed theme icon first (dev-install script and CMake install
    // both provide it); the bundled resource covers running uninstalled.
    QIcon icon = QIcon::fromTheme(app_id);
    if (icon.isNull()) {
        icon = QIcon(QStringLiteral(":/io/github/whatsapp_plasma/WhatsAppPlasma/icons/app-icon.svg"));
    }
    if (!icon.isNull()) {
        QGuiApplication::setWindowIcon(icon);
    }
}
