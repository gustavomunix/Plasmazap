import QtTest
import QtQuick
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma as WA

// W16/T52: honest pairing countdowns (wall clock from issued_at,
// QR <25% warning, code expiry without qrExhausted), offline
// logged_out screen, voluntary logout confirmation.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_OnboardingLoggedOut.qml
import "../src/qml/onboarding" as Onboarding
import "../src/qml/settings" as Settings

TestCase {
    name: "OnboardingLoggedOut"

    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) if (out.indexOf(data[i]) === -1) out.push(data[i]);
        if (item.contentItem && out.indexOf(item.contentItem) === -1) out.push(item.contentItem);
        if (item.header && out.indexOf(item.header) === -1) out.push(item.header);
        if (item.footer && out.indexOf(item.footer) === -1) out.push(item.footer);
        const acts = item.actions || [];
        for (let i = 0; i < acts.length; i++) if (out.indexOf(acts[i]) === -1) out.push(acts[i]);
        return out;
    }
    function findDeep(item, pred) {
        if (!item) return null;
        if (pred(item)) return item;
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) {
            const f = findDeep(kids[i], pred);
            if (f) return f;
        }
        return null;
    }
    function findByName(item, name) {
        return findDeep(item, function(it) { return it.objectName === name; });
    }
    function logoutCalls() {
        return WA.AppController.calls.filter(function(c) { return c[0] === "logout"; });
    }

    property var _retain: []

    Component {
        id: qrComponent
        Window {
            property alias pairPage: page
            width: 600
            height: 800
            visible: true
            Onboarding.PairQrPage { id: page; anchors.fill: parent }
        }
    }

    // QR remaining derives from the wall-clock expiry, not a local
    // decrement seeded at qrTimeoutSecs.
    function test_qr_remaining_from_wall_clock() {
        WA.AppController.qrSide = 1;
        WA.AppController.qrModules = "1";
        WA.AppController.qrTimeoutSecs = 60;
        WA.AppController.qrIssuedAtMs = Date.now() - 30000;
        WA.AppController.qrExpiresAtMs = Date.now() + 30000;
        WA.AppController.qrExhausted = false;
        const win = qrComponent.createObject(null);
        verify(win !== null, "PairQrPage window failed");
        _retain.push(win);
        wait(120);
        const page = win.pairPage;
        verify(page.remaining >= 27 && page.remaining <= 30,
               "remaining must follow expires_at (≈30s), got: " + page.remaining);
        const bar = findByName(page, "qrProgressBar");
        verify(bar !== null, "QR progress bar must exist");
        verify(bar.value > 0.4 && bar.value < 0.6,
               "progress must be ≈half elapsed, got: " + bar.value);
        win.destroy();
    }

    // Warning appears inside the last 25% of the QR lifetime.
    function test_qr_low_time_warning() {
        WA.AppController.qrSide = 1;
        WA.AppController.qrModules = "1";
        WA.AppController.qrTimeoutSecs = 60;
        WA.AppController.qrIssuedAtMs = Date.now() - 55000;
        WA.AppController.qrExpiresAtMs = Date.now() + 5000;
        const win = qrComponent.createObject(null);
        verify(win !== null, "PairQrPage window failed");
        _retain.push(win);
        wait(120);
        const warn = findByName(win.pairPage, "qrLowTimeWarning");
        verify(warn !== null && warn.visible === true,
               "low-time warning must show in the last 25%");
        win.destroy();
    }

    Component {
        id: codeComponent
        Window {
            property alias pairPage: page
            width: 600
            height: 800
            visible: true
            Onboarding.PairCodePage { id: page; anchors.fill: parent }
        }
    }

    // A live code counts down; expiry shows the notice + a way out
    // (Get a new code) even when qrExhausted never fires.
    function test_code_countdown_expires_without_flag() {
        WA.AppController.pairCode = "123456";
        WA.AppController.qrExhausted = false;
        WA.AppController.pairExpiresAtMs = Date.now() + 4000;
        const win = codeComponent.createObject(null);
        verify(win !== null, "PairCodePage window failed");
        _retain.push(win);
        wait(120);
        const page = win.pairPage;
        verify(page.remaining >= 2 && page.remaining <= 4,
               "code countdown must follow pair expiry, got: " + page.remaining);
        WA.AppController.pairExpiresAtMs = Date.now() - 1000;
        page.refreshRemaining();
        wait(60);
        verify(page.codeExpired === true, "past-expiry code must read expired");
        const expired = findByName(page, "expiredMessage");
        verify(expired !== null && expired.visible === true, "expiry notice must show");
        verify(findByName(page, "getNewCodeButton") !== null, "Get a new code button must exist");
        WA.AppController.pairCode = "";
        win.destroy();
    }

    Component {
        id: loggedOutComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Onboarding.LoggedOutPage {
                id: inner
                anchors.fill: parent
                property int pairCount: 0
                property int readCount: 0
                onPairAgainRequested: pairCount++
                onReadOfflineRequested: readCount++
            }
        }
    }

    // Logged-out screen shows the persisted reason and both exits.
    function test_logged_out_reason_and_actions() {
        WA.AppController.errorText = "server logged this device out";
        const win = loggedOutComponent.createObject(null);
        verify(win !== null, "LoggedOutPage window failed");
        _retain.push(win);
        wait(80);
        const page = win.page;
        verify(page.reasonText.indexOf("server logged") !== -1,
               "reason must show, got: " + page.reasonText);
        findByName(page, "readOfflineButton").clicked(null);
        findByName(page, "pairAgainButton").clicked(null);
        wait(30);
        verify(page.readCount === 1 && page.pairCount === 1,
               "both exits must emit once, got read=" + page.readCount + " pair=" + page.pairCount);
        WA.AppController.errorText = "";
        win.destroy();
    }

    Component {
        id: accountComponent
        Window {
            property alias accountPage: page
            width: 600
            height: 800
            visible: true
            Settings.AccountPage { id: page; anchors.fill: parent }
        }
    }

    // Voluntary logout: cancel = 0 calls, confirm = exactly 1.
    function test_logout_confirmation() {
        WA.AppController.calls = [];
        const win = accountComponent.createObject(null);
        verify(win !== null, "AccountPage window failed");
        _retain.push(win);
        wait(80);
        const page = win.accountPage;
        const btn = findByName(page, "logoutButton");
        verify(btn !== null, "logout button must exist");
        btn.clicked(null);
        wait(60);
        const dialog = findByName(page, "logoutConfirmDialog");
        verify(dialog !== null && dialog.visible === true, "logout confirmation must open");
        findByName(page, "logoutCancelButton").clicked(null);
        wait(30);
        verify(logoutCalls().length === 0, "cancel must not log out");
        btn.clicked(null);
        wait(60);
        findByName(page, "logoutConfirmButton").clicked(null);
        wait(30);
        verify(logoutCalls().length === 1,
               "confirm must log out exactly once, got: " + JSON.stringify(WA.AppController.calls));
        win.destroy();
    }
}
