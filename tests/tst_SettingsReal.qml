import QtTest
import QtQuick
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma as WA

// W16/T55: real settings — notifications consumed by the notifier
// (master/preview/sound/mentions-only/calls persisted + read back),
// measured storage with cache clear keeping history, privacy rows
// driven by backend validity/availability, general auto-download +
// keep-archived + enter-sends, about version, local help.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_SettingsReal.qml
import "../src/qml/settings" as Settings
import "../src/qml/chat" as Chat

TestCase {
    name: "SettingsReal"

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
    function modelCalls(model, name) {
        return model.calls.filter(function(c) { return c[0] === name; });
    }

    property var _retain: []

    Component {
        id: notificationsComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Settings.NotificationsPage { id: inner; anchors.fill: parent }
        }
    }

    function modelOf(page, name) {
        const m = findByName(page, name);
        verify(m !== null, name + " stub/real model must exist");
        return m;
    }

    // Switches reflect persisted prefs; flipping writes through.
    function test_notifications_switches_persist() {
        const win = notificationsComponent.createObject(null);
        verify(win !== null, "NotificationsPage window failed");
        _retain.push(win);
        wait(80);
        const page = win.page;
        const model = modelOf(page, "notifySettingsModel");
        const master = findByName(page, "notifyMasterSwitch");
        const preview = findByName(page, "notifyPreviewSwitch");
        verify(master !== null && preview !== null, "notification switches must exist");
        verify(master.checked === true, "master must start on (stub prefs)");
        preview.checked = false;
        wait(40);
        const writes = modelCalls(model, "setNotifyPref");
        verify(writes.length === 1 && writes[0][1] === "preview" && writes[0][2] === false,
               "preview toggle must persist one write, got: " + JSON.stringify(writes));
        win.destroy();
    }

    Component {
        id: storageComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Settings.StoragePage { id: inner; anchors.fill: parent }
        }
    }

    // Measured usage renders; clear asks first (cancel=0, confirm=1).
    function test_storage_usage_and_clear_confirm() {
        const win = storageComponent.createObject(null);
        verify(win !== null, "StoragePage window failed");
        _retain.push(win);
        wait(80);
        const page = win.page;
        const model = modelOf(page, "storageModel");
        const media = findByName(page, "storageMediaValue");
        verify(media !== null && media.description.indexOf("KiB") !== -1,
               "media usage must render measured KiB, got: " + (media ? media.description : "null"));
        findByName(page, "clearCacheButton").clicked(null);
        wait(60);
        const dlg = findByName(page, "clearCacheDialog");
        verify(dlg !== null && dlg.visible === true, "clear confirmation must open");
        findByName(page, "clearCacheCancelButton").clicked(null);
        wait(30);
        verify(modelCalls(model, "clearMediaCache").length === 0, "cancel must clear nothing");
        findByName(page, "clearCacheButton").clicked(null);
        wait(60);
        findByName(page, "clearCacheConfirmButton").clicked(null);
        wait(30);
        verify(modelCalls(model, "clearMediaCache").length === 1,
               "confirm must clear exactly once");
        win.destroy();
    }

    Component {
        id: privacyComponent
        Window {
            property alias page: inner
            width: 600
            height: 900
            visible: true
            Settings.PrivacyPage { id: inner; anchors.fill: parent }
        }
    }

    // Unavailable categories render an honest state, not an empty
    // combo; available combos follow backend valid values.
    function test_privacy_unavailable_and_valid_values() {
        const win = privacyComponent.createObject(null);
        verify(win !== null, "PrivacyPage window failed");
        _retain.push(win);
        wait(80);
        const page = win.page;
        const fake = Qt.createQmlObject("import QtQuick; QtObject { property var calls: []; function setting(c) { return c === 'last' ? 'contacts' : 'all'; } function setSetting(c, v) { calls.push([c, v]); } function settingAvailable(c) { return c !== 'groupadd'; } function validValues(c) { return 'all,contacts,none'; } }", page);
        page.backendModel = fake;
        page.syncSettings();
        wait(40);
        const unavailable = findByName(page, "groupaddUnavailable");
        verify(unavailable !== null && unavailable.visible === true,
               "unavailable category must render its state");
        const lastCombo = findByName(page, "lastSeenCombo");
        verify(lastCombo !== null, "last seen combo must exist");
        verify(lastCombo.count === 3,
               "combo must follow backend valid values, count: " + lastCombo.count);
        win.destroy();
    }

    Component {
        id: generalComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Settings.GeneralPage { id: inner; anchors.fill: parent }
        }
    }

    // Auto-download mode + keep-archived + enter-sends switches live.
    function test_general_toggles() {
        const win = generalComponent.createObject(null);
        verify(win !== null, "GeneralPage window failed");
        _retain.push(win);
        wait(80);
        const page = win.page;
        const model = modelOf(page, "generalSettingsModel");
        const combo = findByName(page, "autoDownloadCombo");
        verify(combo !== null, "auto-download combo must exist");
        combo.currentIndex = 2;
        combo.activated(2);
        wait(40);
        const writes = modelCalls(model, "setAutoDownload");
        verify(writes.length >= 1 && writes[writes.length - 1][1] === "never",
               "mode pick must persist, got: " + JSON.stringify(writes));
        const keep = findByName(page, "keepArchivedSwitch");
        verify(keep !== null, "keep-archived switch must exist");
        keep.checked = false;
        wait(40);
        const kept = modelCalls(model, "setKeepArchived");
        verify(kept.length >= 1 && kept[kept.length - 1][1] === false,
               "keep-archived toggle must persist, got: " + JSON.stringify(kept));
        verify(findByName(page, "enterSendsSwitch") !== null, "enter-sends switch must exist");
        win.destroy();
    }

    Component {
        id: callDevicesComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Settings.CallDevicesPage { id: inner; anchors.fill: parent }
        }
    }

    // T57 correction: call device selectors exist in Settings, list
    // devices, and stay disabled until a capture binding exists.
    function test_call_devices_disabled_with_fallbacks() {
        const win = callDevicesComponent.createObject(null);
        verify(win !== null, "CallDevicesPage window failed");
        _retain.push(win);
        wait(80);
        const page = win.page;
        const mic = findByName(page, "callMicrophoneCombo");
        const spk = findByName(page, "callSpeakerCombo");
        const cam = findByName(page, "callCameraSettingsCombo");
        verify(mic !== null && spk !== null && cam !== null, "all three device selectors must exist");
        verify(mic.enabled === false && spk.enabled === false && cam.enabled === false,
               "device selectors must be disabled until capture binding");
        // (Model entries are i18nc/MediaDevices-derived; the stub has
        // neither, so presence+disabled is the assertion here.)
        win.destroy();
    }

    Component {
        id: aboutComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Settings.AboutPage { id: inner; anchors.fill: parent }
        }
    }

    function test_about_version() {
        const win = aboutComponent.createObject(null);
        verify(win !== null, "AboutPage window failed");
        _retain.push(win);
        wait(60);
        const v = findByName(win.page, "aboutVersion");
        verify(v !== null && v.text.indexOf(WA.AppController.version) !== -1,
               "about must show the controller version, got: " + (v ? v.text : "null"));
        win.destroy();
    }

    Component {
        id: helpComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Settings.HelpPage { id: inner; anchors.fill: parent }
        }
    }

    function test_help_local_sections() {
        const win = helpComponent.createObject(null);
        verify(win !== null, "HelpPage window failed");
        _retain.push(win);
        wait(60);
        const pairing = findByName(win.page, "helpPairingSection");
        verify(pairing !== null, "pairing help section must exist");
        const ban = findByName(win.page, "helpBanSection");
        verify(ban !== null, "ban-risk section must exist");
        win.destroy();
    }

    Component {
        id: composerComponent
        Window {
            property alias composer: inner
            width: 700
            height: 400
            visible: true
            Chat.Composer { id: inner; anchors.fill: parent }
        }
    }

    // Enter-sends off: plain Enter inserts a newline like Ctrl+Enter.
    function test_enter_sends_off_newline() {
        const win = composerComponent.createObject(null);
        verify(win !== null, "Composer window failed");
        _retain.push(win);
        wait(60);
        const c = win.composer;
        const store = findDeep(c, function(it) { return it.enterSends !== undefined; });
        verify(store !== null, "composer settings store must exist");
        store.enterSends = false;
        const field = findByName(c, "composerField");
        field.text = "hi";
        field.cursorPosition = 2;
        let sent = 0;
        c.sendRequested.connect(() => sent++);
        c.handleReturn({ modifiers: 0, accepted: false });
        wait(30);
        verify(sent === 0, "enter-sends off must not send on Enter");
        verify(field.text.indexOf("\n") !== -1, "Enter must insert a newline, got: " + JSON.stringify(field.text));
        store.enterSends = true;
        win.destroy();
    }
}
