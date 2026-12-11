// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <QtCore/QObject>
#include <QtCore/QString>
#include <QtQml/QQmlApplicationEngine>
#include "rust/cxx.h"

void kde_set_about_data(const QString &component, const QString &display_name, const QString &version,
                        const QString &short_description, const QString &homepage,
                        const QString &organization_domain, const QString &desktop_file_name, const QString &bug_address);
void kde_set_application_domain(rust::Str domain);
void kde_init_crash();
void kde_setup_localized_context(QQmlApplicationEngine &engine);
void kde_set_locale(rust::Str locale);
QString kde_i18nc(rust::Str context, rust::Str text);
QObject *kde_root_object(QQmlApplicationEngine &engine);
void kde_set_quit_on_last_window_closed(bool quit);
void kde_set_window_icon_fallback(const QString &app_id);
