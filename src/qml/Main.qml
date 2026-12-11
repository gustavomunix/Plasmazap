// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "onboarding" as Onboarding

Kirigami.ApplicationWindow {
    id: root

    property bool trayActive: false
    property string smokePage: ""
    property bool smokeArmed: false
    property bool smokeDone: false
    // Optional `--smoke-delay=<ms>`: wait before the smoke report so a
    // smoke-page probe can observe post-layout state on a Timer. Default 0
    // keeps the historical quit-immediately behavior.
    property int smokeDelayMs: 0
    property string currentKind: ""

    title: i18nc("@title:window", "Plasmazap")
    visible: false

    // Three-column shell (rail + list + conversation), §4.
    // T42 breakpoints: no fixed desktop minimum; ReadyPage adapts
    // (mobile single-column below 600px, tablet rail below 1024px).
    minimumWidth: Kirigami.Units.gridUnit * 20
    minimumHeight: 640

    // Replaced synchronously in Component.onCompleted (applyState), so this
    // page never paints — but it must not flash a toolbar either (U6a: the
    // ready shell draws its own chrome with the global toolbar disabled).
    pageStack.initialPage: Kirigami.Page {
        title: i18nc("@title", "Plasmazap")
        globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None
    }

    function smokeReport() {
        if (smokeDone)
            return;
        smokeDone = true;
        console.info("SMOKE: window shown " + width + "x" + height);
        Qt.quit();
    }

    // Delayed smoke-report timer for `--smoke-delay` (see smokeDelayMs).
    Timer {
        id: smokeDelayTimer
        interval: root.smokeDelayMs
        repeat: false
        onTriggered: root.smokeReport()
    }

    // Pages are instantiated synchronously with createObject (parented to
    // the stack) and then handed to push/replace as objects. Passing a bare
    // Component lets the PageRow incubate it asynchronously, which Qt reports
    // as "Created graphical object was not placed in the graphics scene".
    Component {
        id: welcomeComp
        Onboarding.WelcomePage {
            onAccepted: (method) => root.showPair(method === "code" ? "code" : "qr")
        }
    }

    Component {
        id: pairQrComp
        Onboarding.PairQrPage {
            onUseOtherMethod: () => root.showPair("code")
        }
    }

    Component {
        id: pairCodeComp
        Onboarding.PairCodePage {
            onUseOtherMethod: () => root.showPair("qr")
        }
    }

    // T52/D3: retained server-logout screen (history kept offline).
    Component {
        id: loggedOutComp
        Onboarding.LoggedOutPage {
            onPairAgainRequested: () => root.showPair("qr")
            onReadOfflineRequested: () => root.showReady()
        }
    }

    Component {
        id: syncingComp
        Kirigami.Page {
            title: i18nc("@title", "Plasmazap")
            ColumnLayout {
                anchors.centerIn: parent
                width: Math.min(parent.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 24)
                spacing: Kirigami.Units.largeSpacing
                QQC2.BusyIndicator {
                    Layout.alignment: Qt.AlignHCenter
                    running: true
                    Accessible.name: i18nc("@info:accessibility", "Linking in progress")
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    text: i18nc("@info", "Linking…")
                    Accessible.name: i18nc("@info:accessibility", "Linking your account. Please wait.")
                }
                // T52: real sync progress from the controller.
                QQC2.ProgressBar {
                    objectName: "syncProgressBar"
                    Layout.fillWidth: true
                    visible: AppController.syncProgress >= 0
                    from: 0
                    to: 100
                    value: Math.max(0, AppController.syncProgress)
                    Accessible.name: i18nc("@info:accessibility", "History sync progress")
                }
                QQC2.Label {
                    Layout.alignment: Qt.AlignHCenter
                    visible: AppController.syncProgress >= 0
                    text: i18nc("@info", "Syncing history… %1%", AppController.syncProgress)
                }
                Kirigami.InlineMessage {
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Error
                    visible: AppController.errorText !== ""
                    text: AppController.errorText
                    actions: [
                        Kirigami.Action {
                            text: i18nc("@action:button", "Try again")
                            icon.name: "view-refresh"
                            // Only a retry/restart invokable the controller actually
                            // exposes can back this; nothing is invented here.
                            visible: typeof AppController.retry === "function" || typeof AppController.restart === "function"
                            onTriggered: {
                                if (typeof AppController.retry === "function")
                                    AppController.retry();
                                else
                                    AppController.restart();
                            }
                        }
                    ]
                }
            }
        }
    }

    Component {
        id: readyComp
        ReadyPage {
        }
    }

    function place(comp) {
        const obj = comp.createObject(pageStack);
        if (!obj) {
            console.warn("place: cannot instantiate " + comp);
            return;
        }
        pageStack.replace(obj);
    }

    function showWelcome() {
        if (currentKind === "welcome")
            return;
        currentKind = "welcome";
        place(welcomeComp);
    }

    function showPair(kind) {
        if (currentKind === kind)
            return;
        currentKind = kind;
        place(kind === "code" ? pairCodeComp : pairQrComp);
    }

    function showSyncing() {
        if (currentKind === "syncing")
            return;
        currentKind = "syncing";
        place(syncingComp);
    }

    function showLoggedOut() {
        if (currentKind === "logged_out")
            return;
        currentKind = "logged_out";
        place(loggedOutComp);
    }

    function showReady() {
        if (currentKind === "ready")
            return;
        currentKind = "ready";
        place(readyComp);
    }

    function applyState() {
        switch (AppController.state) {
        case "onboarding":
            showWelcome();
            break;
        case "pairing":
            // Keep the current pair page; it is already on the stack.
            if (currentKind !== "qr" && currentKind !== "code")
                showPair("qr");
            break;
        case "syncing":
            showSyncing();
            break;
        case "ready":
            showReady();
            break;
        case "logged_out":
            // T52/D3: server logout keeps its own offline screen.
            showLoggedOut();
            break;
        case "disconnected":
            // T41: the disconnect banner lives in ReadyPage; going
            // offline after pairing must not bounce to Welcome.
            if (currentKind !== "ready")
                showReady();
            break;
        default:
            console.warn("applyState: unknown state '" + AppController.state + "', falling back to WelcomePage");
            showWelcome();
            break;
        }
    }

    Connections {
        target: AppController
        function onStateChanged() {
            root.applyState();
        }
    }

    onClosing: (close) => {
        if (root.trayActive) {
            close.accepted = false;
            root.hide();
        }
    }

    onFrameSwapped: {
        if (smokeArmed && smokePage === "")
            smokeReport();
    }

    Component.onCompleted: {
        const args = Qt.application.arguments;
        for (let i = 0; i < args.length; ++i) {
            if (args[i] === "--smoke")
                smokeArmed = true;
            else if (args[i].startsWith("--smoke-page=")) {
                smokeArmed = true;
                smokePage = args[i].substring("--smoke-page=".length);
            } else if (args[i].startsWith("--smoke-delay=")) {
                smokeDelayMs = parseInt(args[i].substring("--smoke-delay=".length), 10) || 0;
            }
        }
        applyState();
        Qt.callLater(() => {
            if (!(Qt.application.arguments.includes("--minimized") && root.trayActive))
                root.show();
            if (smokePage !== "") {
                let page = null;
                try {
                    const comp = Qt.createComponent(Qt.resolvedUrl(smokePage + ".qml"));
                    const obj = comp.status === Component.Ready ? comp.createObject(pageStack) : null;
                    page = obj ? pageStack.push(obj) : null;
                } catch (e) {
                    page = null;
                }
                if (!page) {
                    console.info("SMOKE: page failed " + smokePage);
                    Qt.exit(1);
                    return;
                }
                if (root.smokeDelayMs > 0)
                    smokeDelayTimer.start();
                else
                    Qt.callLater(smokeReport);
            }
        });
    }
}
