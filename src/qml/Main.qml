// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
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
        if (comp.status !== Component.Ready) {
            console.warn("createPage: cannot load " + url + ": " + comp.errorString());
            return null;
        }
        const obj = comp.createObject(pageStack);
        if (!obj)
            console.warn("createPage: cannot instantiate " + url);
        return obj;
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
        currentKind = "ready";
        pageStack.replace(readyShell);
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
        default:
            console.warn("applyState: unknown state '" + AppController.state + "', falling back to WelcomePage");
            showWelcome();
            break;
        }
    }

    // Ready state: adaptive 3-column layout (plan Task 11). Wide shells show
    // a labelled rail plus list and conversation; medium shells collapse the
    // rail to icons and show list or conversation; narrow shells show one
    // column with a back affordance. Non-chat sections are placeholders
    // until their lots land.
    readonly property bool wideShell: root.width >= Kirigami.Units.gridUnit * 65
    readonly property bool mediumShell: root.width >= Kirigami.Units.gridUnit * 40

    Component {
        id: readyShell
        Kirigami.Page {
            id: readyPage
            title: i18nc("@title", "WhatsApp-Plasma")

            property string selectedChat: ""
            property string selectedName: ""
            property string currentSection: "chats"

            ColumnLayout {
                anchors.fill: parent
                spacing: 0

                Kirigami.InlineMessage {
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Error
                    visible: AppController.banned
                    text: AppController.errorText !== "" ? AppController.errorText : i18nc("@info", "This account is temporarily banned by WhatsApp.")
                }

                Kirigami.InlineMessage {
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Error
                    visible: AppController.errorText !== "" && !AppController.banned
                    text: AppController.errorText
                    actions: [
                        Kirigami.Action {
                            text: i18nc("@action:button", "Try again")
                            icon.name: "view-refresh"
                            visible: typeof AppController.retry === "function"
                            onTriggered: AppController.retry()
                        }
                    ]
                }

                RowLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 0

                    Loader {
                        id: railLoader
                        Layout.fillHeight: true
                        Layout.preferredWidth: item ? item.implicitWidth : 0
                        visible: root.mediumShell
                        source: Qt.resolvedUrl("nav/NavRail.qml")
                        onLoaded: {
                            item.labelled = Qt.binding(() => root.wideShell);
                            item.unreadCount = Qt.binding(() => listLoader.item ? listLoader.item.unreadTotal : 0);
                            item.currentSection = Qt.binding(() => readyPage.currentSection);
                            item.profileName = Qt.binding(() => AppController.phoneNumber);
                            item.sectionSelected.connect((section) => readyPage.currentSection = section);
                        }
                    }

                    Kirigami.Separator {
                        Layout.fillHeight: true
                        visible: railLoader.visible
                    }

                    Loader {
                        id: listLoader
                        Layout.fillHeight: true
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                        Layout.fillWidth: !root.wideShell
                        visible: readyPage.currentSection === "chats" && (root.wideShell || readyPage.selectedChat === "")
                        source: Qt.resolvedUrl("chats/ChatListPage.qml")
                        onLoaded: {
                            item.chatSelected.connect((jid, name) => {
                                readyPage.selectedChat = jid;
                                readyPage.selectedName = name;
                                convoLoader.setSource(Qt.resolvedUrl("chat/ChatPage.qml"), {
                                    "chatJid": jid,
                                    "chatName": name,
                                    "showBack": !root.mediumShell
                                });
                            });
                        }
                    }

                    Kirigami.Separator {
                        Layout.fillHeight: true
                        visible: listLoader.visible && convoLoader.visible
                    }

                    Loader {
                        id: convoLoader
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        visible: readyPage.currentSection === "chats" && (root.wideShell || readyPage.selectedChat !== "")
                        source: Qt.resolvedUrl("chat/EmptyChatPage.qml")
                        onLoaded: {
                            if (item && typeof item.navigateBack === "function") {
                                item.navigateBack.connect(() => {
                                    readyPage.selectedChat = "";
                                    readyPage.selectedName = "";
                                });
                            }
                        }
                    }

                    Kirigami.PlaceholderMessage {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        visible: readyPage.currentSection !== "chats"
                        icon.name: "package"
                        text: i18nc("@info", "Coming in a later version")
                        explanation: i18nc("@info", "This section arrives with its own update.")
                    }
                }
            }
        }
    }

    Component {
        id: syncingPage
        Kirigami.Page {
            title: i18nc("@title", "WhatsApp-Plasma")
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
