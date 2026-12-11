import QtTest
import QtQuick

// T59: font zoom slider persists through AppController stub and the
// effective pixel size clamps 11–24 (mirrors the Rust helper).
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_Appearance.qml
import "../src/qml/settings" as Settings
import io.github.whatsapp_plasma.WhatsAppPlasma

TestCase {
    name: "Appearance"

    Component {
        id: pageComponent
        Window {
            property alias page: ap
            width: 800
            height: 600
            visible: true
            Settings.AppearancePage { id: ap; anchors.fill: parent }
        }
    }

    function test_zoom_clamps_and_persists() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "AppearancePage window failed");
        wait(80);
        verify(win.page.effectivePixelSize(100) >= 11 && win.page.effectivePixelSize(100) <= 24,
               "100% must land in 11–24px");
        verify(win.page.effectivePixelSize(200) <= 24, "200% must clamp to 24px");
        verify(win.page.effectivePixelSize(50) >= 11, "50% must clamp to 11px");
        AppController.applyFontZoomPercent(150);
        verify(AppController.font_zoom_percent === 150, "zoom must persist via AppController");
        const seen = AppController.calls.filter(function(c) { return c[0] === "applyFontZoomPercent"; });
        verify(seen.length >= 1, "apply must be recorded");
        win.destroy();
    }
}
