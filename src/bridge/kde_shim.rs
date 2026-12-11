// SPDX-License-Identifier: GPL-3.0-or-later
// The about-data FFI fn mirrors KAboutData setters one-to-one.
#[allow(clippy::too_many_arguments)]
#[cxx::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("kde_shim.h");
        include!("cxx-qt-lib/qstring.h");
        include!("cxx-qt-lib/qqmlapplicationengine.h");
        type QString = cxx_qt_lib::QString;
        type QQmlApplicationEngine = cxx_qt_lib::QQmlApplicationEngine;
        type QObject;

        fn kde_set_about_data(
            component: &QString,
            display_name: &QString,
            version: &QString,
            short_description: &QString,
            homepage: &QString,
            organization_domain: &QString,
            desktop_file_name: &QString,
            bug_address: &QString,
        );
        fn kde_set_application_domain(domain: &str);
        fn kde_init_crash();
        fn kde_setup_localized_context(engine: Pin<&mut QQmlApplicationEngine>);
        fn kde_set_locale(locale: &str);
        // Not extractable by xgettext from runtime strings: when Messages.sh is added, extract Rust msgids
        // with `xgettext --language=C -kkde_i18nc:1c,2` over src/**/*.rs.
        fn kde_i18nc(context: &str, text: &str) -> QString;
        fn kde_root_object(engine: Pin<&mut QQmlApplicationEngine>) -> *mut QObject;
        fn kde_set_quit_on_last_window_closed(quit: bool);
        fn kde_set_window_icon_fallback(app_id: &QString);
    }
}
