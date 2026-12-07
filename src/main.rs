// SPDX-License-Identifier: GPL-3.0-or-later
use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use cxx_qt_lib_extras::QApplication;
use whatsappplasma::APP_ID;
use whatsappplasma::kde_shim::ffi as kde;

const MAIN_QML: &str = "qrc:/qt/qml/io/github/whatsapp_plasma/WhatsAppPlasma/src/qml/Main.qml";

#[derive(Debug, Default)]
struct Args {
    smoke: bool,
    smoke_page: Option<String>,
    minimized: bool,
}

fn parse_args() -> Args {
    let mut a = Args::default();
    for arg in std::env::args().skip(1) {
        if arg == "--smoke" {
            a.smoke = true;
        } else if let Some(p) = arg.strip_prefix("--smoke-page=") {
            a.smoke_page = Some(p.to_owned());
        } else if arg == "--minimized" {
            a.minimized = true;
        }
    }
    a
}

fn main() {
    // notes §D
    cxx_qt::init_crate!(whatsappplasma);
    cxx_qt::init_qml_module!("io.github.whatsapp_plasma.WhatsAppPlasma");
    let args = parse_args();
    log::debug!("args: {args:?}");

    let mut app = QApplication::new();
    kde::kde_set_application_domain(whatsappplasma::BIN_NAME);
    // notes §F: KDE frameworks through our own shim
    kde::kde_set_about_data(
        &QString::from(whatsappplasma::BIN_NAME),
        &kde::kde_i18nc("@title", "WhatsApp-Plasma"),
        &QString::from(env!("CARGO_PKG_VERSION")),
        &kde::kde_i18nc("@info", "Unofficial WhatsApp client for Plasma"),
        &QString::from("https://github.com/whatsapp-plasma/whatsapp-plasma"),
    );
    kde::kde_init_crash();
    QGuiApplication::set_desktop_file_name(&QString::from(APP_ID));
    if std::env::var_os("QT_QUICK_CONTROLS_STYLE").is_none() {
        // SAFETY: single-threaded at this point.
        unsafe { std::env::set_var("QT_QUICK_CONTROLS_STYLE", "org.kde.desktop") };
    }

    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine) = engine.as_mut() {
        kde::kde_setup_localized_context(engine.as_mut());
        engine.as_mut().load(&QUrl::from(MAIN_QML));
        if kde::kde_root_object(engine.as_mut()).is_null() {
            eprintln!("failed to load {MAIN_QML}");
            std::process::exit(1);
        }
    }
    let code = app.as_mut().map_or(1, |app| app.exec());
    std::process::exit(code);
}
