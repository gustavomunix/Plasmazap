// SPDX-License-Identifier: GPL-3.0-or-later
// Conversation column (Kaidan ChatPage structure, NeoChat TimelineView
// chrome): avatar/name/typing header, end-to-end notice card, date pills,
// quoted replies, a New-messages divider, delivery ticks, jump-to-bottom
// with count, composer with reply/edit bar, and a locked-chat gate.
// Locked chats stay unloadable in the model (`MessageState` refuses);
// the gate renders the blur plus an unlock action.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    signal sendRequested(string chatJid, string body)
    signal navigateBack()

    property string chatJid: ""
    property string chatName: ""
    property bool peerTyping: false
    property bool showBack: false

    title: page.chatName !== "" ? page.chatName : i18nc("@title", "Chat")

    // First-seen row per day drives the date pills. Model resets (openChat)
    // clear it; delegates are created in row order on first fill.
    property var _firstIndexForDay: ({})

    function dayKey(ts) {
        return Qt.formatDate(new Date(ts * 1000), Qt.locale(), "yyyy-MM-dd");
    }

    function isDayBreak(index, ts) {
        const key = page.dayKey(ts);
        if (page._firstIndexForDay[key] === undefined) {
            page._firstIndexForDay[key] = index;
            return true;
        }
        return page._firstIndexForDay[key] === index;
    }

    function resetDays() {
        page._firstIndexForDay = ({});
    }

    header: RowLayout {
        spacing: Kirigami.Units.smallSpacing

        QQC2.ToolButton {
            visible: page.showBack
            icon.name: "go-previous"
            text: i18nc("@action:button", "Back")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Back to chats")
            onClicked: page.navigateBack()
        }

        Rectangle {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            radius: width / 2
            color: Kirigami.Theme.alternateBaseColor
            border.color: Kirigami.Theme.disabledTextColor
            QQC2.Label {
                anchors.centerIn: parent
                text: page.chatName !== "" ? page.chatName.charAt(0).toUpperCase() : "?"
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                font.bold: true
                text: page.chatName !== "" ? page.chatName : i18nc("@info", "Chat")
            }

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                color: Kirigami.Theme.disabledTextColor
                text: page.peerTyping ? i18nc("@info", "typing…") : ""
                visible: page.peerTyping
            }
        }
    }

    MessageModel {
        id: timelineModel
    }

    onChatJidChanged: {
        page.resetDays();
        if (page.chatJid !== "")
            timelineModel.openChat(page.chatJid);
    }

    Component.onCompleted: {
        if (page.chatJid !== "")
            timelineModel.openChat(page.chatJid);
    }

    ListView {
        id: timeline
        model: timelineModel
        spacing: Kirigami.Units.smallSpacing

        header: Kirigami.InlineMessage {
            width: timeline.width
            type: Kirigami.MessageType.Information
            text: i18nc("@info", "Messages are end-to-end encrypted. No one outside of this chat can read them.")
        }

        headerPositioning: ListView.InlineHeader

        delegate: MessageDelegate {
            width: timeline.width
            locked: timelineModel.locked
            showDateHeader: page.isDayBreak(index, ts)
            dateLabel: Qt.formatDate(new Date(ts * 1000), Qt.SystemLocaleLongDate)
            onReplyRequested: (msgId) => composer.replyToBody = msgId
            onEditRequested: (msgId, body) => composer.editingBody = body
        }

        onAtYEndChanged: {
            if (atYEnd) {
                page._newBelow = 0;
                page._readBaseline = timeline.count;
            } else {
                page._readBaseline = Math.min(page._readBaseline, timeline.count);
            }
        }

        onCountChanged: {
            if (!timeline.atYEnd && timeline.count > page._readBaseline)
                page._newBelow = timeline.count - page._readBaseline;
        }

        // Jump-to-bottom with pending count (Kaidan go-down overlay idiom).
        QQC2.RoundButton {
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: Kirigami.Units.largeSpacing
            icon.name: "go-down-symbolic"
            text: page._newBelow > 0 ? String(page._newBelow) : ""
            Accessible.name: i18nc("@action:button", "Jump to latest messages")
            visible: !timeline.atYEnd && timeline.count > 0
            onClicked: timeline.positionViewAtEnd()
        }
    }

    property int _newBelow: 0
    property int _readBaseline: 0

    // Locked-chat gate: the model withholds rows until `unlockChat`.
    Rectangle {
        anchors.fill: parent
        color: Kirigami.Theme.backgroundColor
        opacity: 0.72
        visible: timelineModel.locked
    }
    ColumnLayout {
        anchors.centerIn: parent
        spacing: Kirigami.Units.largeSpacing
        visible: timelineModel.locked

        Kirigami.Icon {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 3
            Layout.preferredHeight: Kirigami.Units.gridUnit * 3
            source: "object-locked"
        }

        QQC2.Label {
            Layout.alignment: Qt.AlignHCenter
            text: i18nc("@info", "This chat is locked")
        }

        QQC2.Button {
            Layout.alignment: Qt.AlignHCenter
            icon.name: "object-unlocked"
            text: i18nc("@action:button", "Unlock chat")
            Accessible.name: i18nc("@action:button", "Unlock this chat for this session")
            onClicked: timelineModel.unlockChat(page.chatJid)
        }
    }

    footer: Composer {
        id: composer
        width: parent.width
        enabled: !timelineModel.locked
        onSendRequested: (body) => page.sendRequested(page.chatJid, body)
        onPreviewDismissed: {
            composer.replyToBody = "";
            composer.replyToSender = "";
            composer.editingBody = "";
        }
    }
}
