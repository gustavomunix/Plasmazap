// SPDX-License-Identifier: GPL-3.0-or-later
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use cxx_qt_lib_extras::QApplication;
use whatsappplasma::backend::accounts::{acquire_instance_lock, data_root};
use whatsappplasma::backend::actor::{ActorDeps, run_actor};
use whatsappplasma::backend::keystore::Oo7Store;
use whatsappplasma::backend::messages::{Command, DomainEvent, EventSink, hub};
use whatsappplasma::backend::session::WaLink;
use whatsappplasma::desktop::tray::install_tray;
use whatsappplasma::kde_shim::ffi as kde;
use whatsappplasma::{APP_ID, DISPLAY_NAME};

const HOMEPAGE: &str = "https://github.com/whatsapp-plasma/whatsapp-plasma";
const BUG_ADDRESS: &str = "https://github.com/whatsapp-plasma/whatsapp-plasma/issues";
// Reverse of the APP_ID prefix (io.github.whatsapp_plasma).
const ORG_DOMAIN: &str = "whatsapp_plasma.github.io";
const MAIN_QML: &str = "qrc:/qt/qml/io/github/whatsapp_plasma/WhatsAppPlasma/src/qml/Main.qml";

/// Forwards actor events to the process-global hub (which fans out to the Qt sink).
struct HubSink;

impl EventSink for HubSink {
    fn emit(&self, ev: DomainEvent) -> bool {
        hub().emit(ev)
    }
}

#[derive(Debug, Default)]
struct Args {
    smoke: bool,
    smoke_page: Option<String>,
    debug_names: bool,
    debug_repair: bool,
}

impl Args {
    fn is_smoke(&self) -> bool {
        self.smoke || self.smoke_page.is_some()
    }
}

fn parse_args() -> Args {
    let mut a = Args::default();
    for arg in std::env::args().skip(1) {
        if arg == "--smoke" {
            a.smoke = true;
        } else if arg == "--debug-names" {
            a.debug_names = true;
        } else if arg == "--debug-repair" {
            a.debug_repair = true;
        } else if let Some(p) = arg.strip_prefix("--smoke-page=") {
            a.smoke_page = Some(p.to_owned());
        }
    }
    a
}

fn main() -> ExitCode {
    // notes §D
    cxx_qt::init_crate!(whatsappplasma);
    cxx_qt::init_qml_module!("io.github.whatsapp_plasma.WhatsAppPlasma");
    let args = parse_args();
    let smoke = args.is_smoke();

    // Headless aggregate diagnostics: no Qt, no network, no secrets printed.
    if args.debug_names {
        return whatsappplasma::debug_names::run();
    }
    if args.debug_repair {
        return whatsappplasma::debug_names::run_repair();
    }

    // Smoke runs are hermetic and never start the actor or touch real data.
    let _smoke_tmp;
    if smoke {
        let dir =
            std::env::temp_dir().join(format!("whatsapp-plasma-smoke-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("data"));
        let _ = std::fs::create_dir_all(dir.join("config"));
        // SAFETY: before QApplication::new(), so no Qt/plugin threads exist yet.
        unsafe {
            std::env::set_var("XDG_DATA_HOME", dir.join("data"));
            std::env::set_var("XDG_CONFIG_HOME", dir.join("config"));
        }
        _smoke_tmp = dir;
    }

    let _ = env_logger::try_init();
    log::debug!("args: {args:?}");

    // Single instance (non-smoke only); the lock is held for the process lifetime.
    let _instance_lock;
    if !smoke {
        match acquire_instance_lock(&data_root()) {
            Ok(Some(lock)) => _instance_lock = lock,
            Ok(None) => {
                eprintln!("{DISPLAY_NAME} is already running");
                return ExitCode::SUCCESS;
            }
            Err(e) => {
                eprintln!("failed to acquire the instance lock: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    // Backend actor on the tokio runtime; never on the Qt thread.
    let mut _actor_task = None;
    if !smoke {
        let (tx, rx) =
            tokio::sync::mpsc::channel(whatsappplasma::backend::messages::HUB_COMMAND_CAPACITY);
        hub().set_command_sender(tx);
        _actor_task = Some(whatsappplasma::runtime().spawn(run_actor(
            ActorDeps {
                root: data_root(),
                link: Arc::new(WaLink::new()),
                keys: Arc::new(Oo7Store::new()),
                sink: Arc::new(HubSink),
            },
            rx,
        )));
    }

    if std::env::var_os("QT_QUICK_CONTROLS_STYLE").is_none() {
        // SAFETY: before QApplication::new(), so no Qt/plugin threads exist yet.
        unsafe { std::env::set_var("QT_QUICK_CONTROLS_STYLE", "org.kde.desktop") };
    }
    let mut app = QApplication::new();
    kde::kde_set_application_domain(whatsappplasma::BIN_NAME);
    // notes §F: KDE frameworks through our own shim
    kde::kde_set_about_data(
        &QString::from(whatsappplasma::BIN_NAME),
        &kde::kde_i18nc("@title", DISPLAY_NAME),
        &QString::from(env!("CARGO_PKG_VERSION")),
        &kde::kde_i18nc("@info", "Unofficial WhatsApp client for Plasma"),
        &QString::from(HOMEPAGE),
        &QString::from(ORG_DOMAIN),
        &QString::from(APP_ID),
        &QString::from(BUG_ADDRESS),
    );
    kde::kde_init_crash();
    QGuiApplication::set_desktop_file_name(&QString::from(APP_ID));
    // Window/taskbar icon: the bundled SVG resource first (a stale
    // theme/flatpak icon must never shadow it), installed theme icon only
    // as fallback (src/app_icon.qrc).
    kde::kde_set_window_icon_fallback(&QString::from(APP_ID));

    let mut engine = QQmlApplicationEngine::new();
    let Some(mut eng) = engine.as_mut() else {
        eprintln!("failed to create the QML engine");
        hub().send(Command::Shutdown);
        return ExitCode::FAILURE;
    };
    kde::kde_setup_localized_context(eng.as_mut());
    eng.as_mut().load(&QUrl::from(MAIN_QML));
    if kde::kde_root_object(eng.as_mut()).is_null() {
        eprintln!("failed to load {MAIN_QML}");
        hub().send(Command::Shutdown);
        return ExitCode::FAILURE;
    }
    // F4: pin the qrc icon on the QML window that now exists (the
    // pre-load call above only set the application icon).
    kde::kde_set_window_icon_fallback(&QString::from(APP_ID));
    if !smoke {
        // Sets the root window's `trayActive` property when a tray is installed;
        // Main.qml honours `--minimized` only when that property is true.
        let _ = install_tray(eng.as_mut());
    }
    let code = app.as_mut().map_or(1, |app| app.exec());
    // Drop the engine before the app so QML teardown warnings still reach stderr.
    drop(engine);
    drop(app);

    if let Some(task) = _actor_task {
        hub().send(Command::Shutdown);
        // Give the actor at most 2 s to shut the link down cleanly.
        let _ = whatsappplasma::runtime()
            .block_on(async move { tokio::time::timeout(Duration::from_secs(2), task).await });
    }
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
