// SPDX-License-Identifier: GPL-3.0-or-later
use cmake_package::find_package;
use cxx_qt_build::{CxxQtBuilder, QmlModule};
use std::path::{Path, PathBuf};

const APP_ID: &str = "io.github.whatsapp_plasma.WhatsAppPlasma";

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn rel(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn main() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-env-changed=KF6_INCLUDE_DIR");
    println!("cargo:rerun-if-env-changed=KF6_LIB_DIR");
    println!("cargo:rerun-if-env-changed=QMAKE");

    let mut all = Vec::new();
    walk(Path::new("src"), &mut all);
    all.sort();

    let qml: Vec<String> = all
        .iter()
        .filter(|p| p.starts_with("src/qml") && p.extension().is_some_and(|e| e == "qml"))
        .map(|p| rel(p))
        .collect();
    let bridges: Vec<String> = all
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .filter(|p| {
            let t = std::fs::read_to_string(p).unwrap_or_default();
            t.contains("#[cxx_qt::bridge") || t.contains("#[cxx::bridge")
        })
        .map(|p| rel(p))
        .collect();
    let cpps: Vec<String> = all
        .iter()
        .filter(|p| {
            p.parent() == Some(Path::new("src/cpp")) && p.extension().is_some_and(|e| e == "cpp")
        })
        .map(|p| rel(p))
        .collect();

    let mut builder =
        CxxQtBuilder::new_qml_module(QmlModule::new(APP_ID).qml_files(qml)).files(bridges);
    // App-icon fallback resource (window/taskbar icon when not installed).
    builder = builder.qrc("src/app_icon.qrc");
    // QML-free chat date bucket (ChatTime.js) for ChatDelegate.qml.
    builder = builder.qrc("src/chat_time.qrc");
    // Chat timeline backdrop (Kaidan chat-page-background.svg bundled from
    // data/images, same pattern as the app icon).
    builder = builder.qrc("src/chat_bg.qrc");

    if !cpps.is_empty() {
        // notes §C/§F: KF6 via cmake-package; ki18n's klocalizedqmlcontext.h needs the header-only QtQmlIntegration dir.
        let qmake = std::env::var("QMAKE").unwrap_or_else(|_| "qmake".into());
        let out = std::process::Command::new(qmake)
            .args(["-query", "QT_INSTALL_HEADERS"])
            .output()
            .expect("qmake -query");
        let hdrs = String::from_utf8(out.stdout).expect("utf8");
        let mut incs: Vec<String> = vec![
            format!("{}/QtQmlIntegration", hdrs.trim()),
            "src/cpp".into(),
        ];
        if let Ok(d) = std::env::var("KF6_INCLUDE_DIR") {
            incs.push(format!("{d}/KStatusNotifierItem"));
        }
        if let Ok(d) = std::env::var("KF6_LIB_DIR") {
            println!("cargo:rustc-link-search=native={d}");
        }
        // The ONLY place KF6 frameworks are linked; it already covers everything P0 needs
        // (CoreAddons, I18n, Crash, StatusNotifierItem, Notifications) so later lots never edit build.rs.
        for (pkg, targets) in [
            ("KF6StatusNotifierItem", &["KF6::StatusNotifierItem"][..]),
            ("KF6CoreAddons", &["KF6::CoreAddons"]),
            ("KF6I18n", &["KF6::I18n", "KF6::I18nQml"]),
            ("KF6Crash", &["KF6::Crash"]),
            ("KF6Notifications", &["KF6::Notifications"]),
        ] {
            let p = find_package(pkg)
                .find()
                .unwrap_or_else(|e| panic!("{pkg}: {e:?}"));
            for t in targets {
                let t = p.target(*t).unwrap_or_else(|| panic!("{t}"));
                t.link();
                incs.extend(t.include_directories.clone());
            }
        }
        builder = builder.qt_module("Widgets").qt_module("DBus");
        for c in &cpps {
            builder = builder.cpp_file(c.as_str());
        }
        // SAFETY: closure only adds include dirs (notes §C).
        builder = unsafe {
            builder.cc_builder(move |cc| {
                for d in &incs {
                    cc.include(d);
                }
            })
        };
    }
    builder.build();
}
