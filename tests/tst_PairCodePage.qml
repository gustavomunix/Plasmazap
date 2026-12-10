import QtTest
import QtQuick
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma as WA

// Labs-patterns T4: PairCodePage states (empty / sending / code /
// expired / error) driven by AppController.pairCode, qrExhausted and
// errorText. Runs against the stub module (recipe: tst_ChatSwitch):
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_PairCodePage.qml
// tests/labs_wave1_qml.rs runs the same command through cargo test.
import "../src/qml/onboarding" as Onboarding

TestCase {
    name: "PairCodePage"

    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++)
            out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) {
            if (out.indexOf(data[i]) === -1)
                out.push(data[i]);
        }
        if (item.contentItem && out.indexOf(item.contentItem) === -1)
            out.push(item.contentItem);
        return out;
    }

    function findDeep(item, pred) {
        if (!item)
            return null;
        if (pred(item))
            return item;
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) {
            const found = findDeep(kids[i], pred);
            if (found)
                return found;
        }
        return null;
    }

    function findByName(item, name) {
        return findDeep(item, function(it) {
            return it.objectName === name;
        });
    }

    Component {
        id: pageComponent
        Window {
            property alias pairPage: pairPageItem
            width: Kirigami.Units.gridUnit * 24
            height: Kirigami.Units.gridUnit * 30
            visible: true

            Onboarding.PairCodePage {
                id: pairPageItem
                anchors.fill: parent
            }
        }
    }

    function resetStub() {
        WA.AppController.pairCode = "";
        WA.AppController.qrExhausted = false;
        WA.AppController.errorText = "";
        WA.AppController.calls = [];
    }

    function makePage() {
        resetStub();
        const win = pageComponent.createObject(null);
        verify(win !== null, "PairCodePage window failed to instantiate");
        wait(80);
        return win;
    }

    // Error state: a controller error renders the error banner.
    function test_error_state_renders() {
        const win = makePage();
        WA.AppController.errorText = "Invalid phone number";
        wait(80);
        const banner = findByName(win.pairPage, "errorMessage");
        verify(banner !== null, "error banner must exist");
        verify(banner.visible, "error banner must show when errorText is set");
        verify(String(banner.text).indexOf("Invalid phone number") !== -1,
            "banner must carry the error text, got '" + banner.text + "'");
        win.destroy();
        resetStub();
    }

    // Sending state: requesting a code flips `sending` on and shows
    // the sending row until the code (or an error) arrives.
    function test_sending_then_code_state() {
        const win = makePage();
        const phone = findByName(win.pairPage, "phoneField");
        verify(phone !== null, "phone field must exist");
        const getCode = findByName(win.pairPage, "getCodeButton");
        verify(getCode !== null, "Get code button must exist");
        verify(!getCode.enabled, "empty phone must keep Get code disabled (empty state)");

        phone.text = "+5511999999999";
        wait(40);
        verify(getCode.enabled, "filled phone must enable Get code");
        getCode.clicked();
        wait(80);
        verify(WA.AppController.calls.some(function(c) {
            return c[0] === "startCodePairing" && c[1] === "+5511999999999";
        }), "click must call startCodePairing with the typed number, calls = " + JSON.stringify(WA.AppController.calls));
        verify(win.pairPage.sending === true, "page must enter the sending state after requesting a code");
        const sending = findByName(win.pairPage, "sendingState");
        verify(sending !== null && sending.visible, "sending row must be visible while waiting");

        WA.AppController.pairCode = "ABCD-EFGH";
        wait(80);
        verify(win.pairPage.sending === false, "arriving code must leave the sending state");
        const card = findByName(win.pairPage, "codeCard");
        verify(card !== null && card.visible, "code card must show once pairCode arrives");
        verify(findByName(win.pairPage, "copyCodeButton") !== null, "copy button must exist beside the code");
        win.destroy();
        resetStub();
    }

    // Expired state: qrExhausted with no live code shows the expiry
    // notice instead of a stale code.
    function test_expired_state_renders() {
        const win = makePage();
        WA.AppController.qrExhausted = true;
        wait(80);
        const expired = findByName(win.pairPage, "expiredMessage");
        verify(expired !== null, "expiry notice must exist");
        verify(expired.visible, "expiry notice must show when qrExhausted and no code is live");
        // The notice text itself is i18n() and cannot evaluate under a
        // bare runner (no i18nc); labs_wave1_qml.rs pins it on source.
        verify(expired.type !== undefined, "expiry notice must be a typed inline message");
        win.destroy();
        resetStub();
    }
}
