// SPDX-License-Identifier: GPL-3.0-or-later
// F4 proving tests: composer width is proven at runtime by
// tests/tst_Composer.qml (qmltestrunner); these pin the icon contract:
// the window icon is the qrc copy of the data SVG, and neither the
// window nor the tray may prefer a stale installed theme icon over it.

const QRC_ICON: &str = ":/io/github/whatsapp_plasma/WhatsAppPlasma/icons/app-icon.svg";

#[test]
fn f4_window_icon_is_qrc_copy() {
    // Runtime probe (offscreen --smoke with a temporary qInfo in
    // kde_set_window_icon_fallback, since reverted) proved the qrc icon
    // loads and QGuiApplication::windowIcon() is non-null — yet the live
    // taskbar icon stayed old. Kirigami.ApplicationWindow exposes no
    // QML `icon` property (assigning one is a QML error, probed), so the
    // window icon must be pinned from C++: the shim sets the icon on
    // every existing top-level window, and main.rs calls it again after
    // the QML window exists.
    let shim = include_str!("../src/cpp/kde_shim.cpp");
    let qrc_at = shim
        .find(QRC_ICON)
        .expect("kde_shim must load the qrc app icon");
    let theme_at = shim[qrc_at..]
        .find("QIcon::fromTheme")
        .expect("kde_shim keeps the theme icon as fallback");
    assert!(
        qrc_at + theme_at > qrc_at,
        "F4: qrc icon must be tried before the theme fallback"
    );
    assert!(
        shim.contains("topLevelWindows") && shim.contains("setIcon(icon)"),
        "F4: shim must pin the qrc icon on existing top-level windows"
    );
    let main_rs = include_str!("../src/main.rs");
    assert_eq!(
        main_rs.matches("kde_set_window_icon_fallback").count(),
        2,
        "F4: main.rs must call the window-icon shim before and after QML load"
    );
}

#[test]
fn f4_tray_icon_is_qrc_first() {
    // base_app_icon() is qrc-first, but both call sites bypassed it with
    // setIconByName whenever any theme icon existed — a stale installed
    // hicolor/flatpak copy then shadowed the new design forever.
    let tray = include_str!("../src/cpp/tray.cpp");
    assert!(
        !tray.contains("hasThemeIcon"),
        "F4: tray must not prefer a theme icon by name over the qrc icon"
    );
    assert!(
        tray.contains("setIconByPixmap(base_app_icon().pixmap(64, 64))"),
        "F4: tray must paint the qrc-first base icon"
    );
}
