// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ApplicationWindow {
    id: root

    property bool trayActive: false
    property string smokePage: ""
    property bool smokeArmed: false
    property bool smokeDone: false
    property string currentKind: ""

    title: i18nc("@title:window", "WhatsApp-Plasma")
    visible: false

    pageStack.initialPage: Kirigami.Page {
        title: i18nc("@title", "WhatsApp-Plasma")
    }

    function smokeReport() {
        if (smokeDone)
            return;
        smokeDone = true;
        console.info("SMOKE: window shown " + width + "x" + height);
        Qt.quit();
    }

    function createPage(url) {
        const comp = Qt.createComponent(Qt.resolvedUrl(url));
        if (comp.status !== Component.Ready)
            return null;
        return comp.createObject(pageStack);
    }

    function showWelcome() {
        if (currentKind === "welcome")
            return;
        const page = createPage("onboarding/WelcomePage.qml");
        if (!page)
            return;
        page.accepted.connect(function (method) {
            showPair(method === "code" ? "code" : "qr");
        });
        currentKind = "welcome";
        pageStack.replace(page);
    }

    function showPair(kind) {
        if (currentKind === kind)
            return;
        const page = createPage(kind === "code" ? "onboarding/PairCodePage.qml" : "onboarding/PairQrPage.qml");
        if (!page)
            return;
        page.useOtherMethod.connect(function () {
            showPair(kind === "code" ? "qr" : "code");
        });
        currentKind = kind;
        pageStack.replace(page);
    }

    function showSyncing() {
        if (currentKind === "syncing")
            return;
        currentKind = "syncing";
        pageStack.replace(syncingPage);
    }

    function showReady() {
        if (currentKind === "ready")
            return;
        const page = createPage("ReadyPage.qml");
        if (!page)
            return;
        currentKind = "ready";
        pageStack.replace(page);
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
        }
    }

    Component {
        id: syncingPage
        Kirigami.Page {
            title: i18nc("@title", "WhatsApp-Plasma")
            Column {
                anchors.centerIn: parent
                spacing: Kirigami.Units.largeSpacing
                QQC2.BusyIndicator {
                    anchors.horizontalCenter: parent.horizontalCenter
                    running: true
                }
                QQC2.Label {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: i18nc("@info", "Linking…")
                }
            }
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
                Qt.callLater(smokeReport);
            }
        });
    }
}
