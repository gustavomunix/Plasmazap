// SPDX-License-Identifier: GPL-3.0-or-later
#[cxx::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("kde_shim.h");
        include!("cxx-qt-lib/qstring.h");
        include!("cxx-qt-lib/qqmlapplicationengine.h");
        type QString = cxx_qt_lib::QString;
        type QQmlApplicationEngine = cxx_qt_lib::QQmlApplicationEngine;
        type QObject;

        fn kde_set_about_data(component: &QString, display_name: &QString, version: &QString,
                              short_description: &QString, homepage: &QString);
        fn kde_set_application_domain(domain: &str);
        fn kde_init_crash();
        fn kde_setup_localized_context(engine: Pin<&mut QQmlApplicationEngine>);
        fn kde_i18nc(context: &str, text: &str) -> QString;
        fn kde_root_object(engine: Pin<&mut QQmlApplicationEngine>) -> *mut QObject;
        fn kde_set_quit_on_last_window_closed(quit: bool);
    }
}
