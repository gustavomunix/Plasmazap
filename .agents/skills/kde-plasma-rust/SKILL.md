---
name: kde-plasma-rust
description: Use before any Rust, cxx-qt, Kirigami, KF6, QML, notification, tray, i18n, desktop-file, icon, Flatpak or packaging work in this repo. It is a consultable index of the official KDE developer docs, telling you which reference file to read for each concern.
---

# KDE Plasma + Rust reference

Read the file listed for your concern **before** writing code. The paths below are relative to `references/`. Each
directory holds an `index.md` (or `_index.md`) and, for tutorials, the full sample sources.

## Rules

1. **The documented scheme wins over ad-hoc choices.** Follow the layout, APIs and versions shown here (cxx-qt 0.8.x,
   edition 2024, Corrosion for install). Deviate only where the spec (`docs/superpowers/specs/`, §14.2) says so.
2. **Colours come from `Kirigami.Theme`** and spacing/sizes from `Kirigami.Units`. Typography uses `Kirigami.Heading` and the theme fonts.
3. **No hardcoded styling.** That means no literal colours, pixel sizes or fonts, and no custom QQC2 style. The app must look right under Breeze light and dark and under any user theme.
4. **cxx-qt APIs that are not covered here** (Threading/`qt_thread()`, `QAbstractListModel` subclasses, `CxxQtBuilder` C++ hooks,
   cxx-kde-frameworks beyond KCrash/KCoreAddons/KI18n) must be verified against the cxx-qt 0.8 book
   (https://kdab.github.io/cxx-qt/book/) and its `examples/`. Say in the code or plan that you verified them there.
5. Use KDE components (Kirigami, KirigamiAddons, KNotifications) before writing your own.
6. Use `i18n()`/`i18nc()` for every user-visible string.

## Index by concern

| Concern | Read |
|---|---|
| Project layout, Cargo, build.rs, main.rs, CMake/Corrosion install | `rust/rust-app/index.md` + `rust/rust-app/simplemdviewer_final/` |
| Minimal Kirigami + Rust (current versions) | `kirigami/setup-rust/` (index.md, build.rs, Cargo.toml, CMakeLists.txt, src/) |
| cxx-qt bridge, QObjects, `#[qproperty]`, `#[qinvokable]`, `#[auto_cxx_name]` | `rust/rust-app/index.md` (mdconverter.rs), then the cxx-qt book |
| KCrash / KAboutData / KI18n from Rust | `rust/rust-bindings/` |
| Mixed C++/Rust (tray shim fallback) | `rust/rust-mixed/index.md` |
| Backend objects and models exposed to QML | `kirigami/advanced-connect_backend/`, `kirigami/advanced-connect_models/` (C++ shapes; mirror them in cxx-qt) |
| Pages, pageStack/PageRow, columns | `kirigami/introduction-pages/`, `kirigami/components-pagerow_pagestack/`, `kirigami/components-scrollablepages_listviews/` |
| Drawers | `kirigami/components-drawers/` |
| Lists, delegates, chips | `kirigami/introduction-listviews/`, `kirigami/components-listview/`, `kirigami/components-chips/`, `kirigami/addons-delegates/` |
| Actions, toolbars, dialogs, inline messages, cards, progress | `kirigami/{introduction-actions,components-actions,components-actiontoolbar,introduction-dialogs,components-dialogs,components-inlinemessages,components-card,components-progressbars}/` |
| Other controls | `kirigami/components-controls/` |
| Settings pages (FormCard), About page | `kirigami/addons-introduction/`, `kirigami/addons-about/`, `kirigami/components-formlayouts/` |
| Colours, typography | `kirigami/style-colors/`, `kirigami/style-typography/` |
| Notifications, `.notifyrc`, reply action | `notifications/index.md` |
| Tray (KStatusNotifierItem vs SystemTrayIcon) | `kirigami/addons-delegates/index.md` (pointer), api.kde.org KStatusNotifierItem, `rust/rust-mixed/index.md` |
| Settings storage via KConfig (optional) | `configuration/introduction.md`, `configuration/kconfig_xt.md` |
| i18n | `rust/rust-bindings/index.md` (ki18n setup), `i18n/translations-i18n.md` (i18nc conventions, extraction) |
| `.desktop` file, install | `desktop-file/_index.md` |
| Icons | `icons/features/_index.md`, `icons/hig/` |
| Flatpak | `rust/rust-flatpak/index.md`, `rust/rust-app/simplemdviewer_final/org.kde.simplemdviewer.json`, `flatpak/{manifest,packaging,integration,publishing}.md` |
| HIG | `hig/kde_app_design.md` first, then `hig/{layout_and_nav,displaying_content,getting_input,status_changes,text_and_labels,accessibility,simple_by_default,powerful_when_needed}.md` |
| GUI tests (AT-SPI/Appium) | `gui-tests/index.md` |
| D-Bus (only if needed) | `dbus/` |
| Common pitfalls | `pitfalls/_index.md` |

Note: the sample `Cargo.toml`/`Cargo.lock` files under `references/` are documentation. They are not workspace members.
Never add them to a workspace.

## Attribution and license

The files under `references/` are copied unmodified from KDE's developer documentation, develop-kde-org
(https://invent.kde.org/documentation/develop-kde-org, commit d211c6bb, 2026-11-29). They are © KDE contributors and
licensed **CC-BY-SA-4.0** (`CC-BY-SA-4.0.txt`). The repo also ships `GPL-3.0-or-later.txt` for its site code.
One image larger than 300 KB was skipped (`kirigami/components-listview/listview-header.png`). Hugo shortcodes
such as `{{< readfile >}}` refer to sibling files in the same directory.

To refresh, re-copy the same subtrees from `labs/develop-kde-org/content/` (see the spec, §14.1) with
`rsync -a --max-size=300k`.
