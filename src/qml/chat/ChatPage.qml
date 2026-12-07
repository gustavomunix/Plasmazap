// SPDX-FileCopyrightText: 2017 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2017 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2018 Ilya Bizyaev <bizyaev@zoho.com>
// SPDX-FileCopyrightText: 2019 Xavier <xavi@delape.net>
// SPDX-FileCopyrightText: 2019 Robert Maerkisch <zatrox@kaidan.im>
// SPDX-FileCopyrightText: 2019 Filipe Azevedo <pasnox@gmail.com>
// SPDX-FileCopyrightText: 2019 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: 2019 Yury Gubich <blue@macaw.me>
// SPDX-FileCopyrightText: 2022 Mathis Brüchert <mbb@kaidan.im>
// SPDX-FileCopyrightText: 2022 Tibor Csötönyi <work@taibsu.de>
// SPDX-FileCopyrightText: 2023 Bhavy Airi <airiraghav@gmail.com>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Conversation column (Kaidan ChatPage structure): avatar/name/typing
// header, end-to-end notice card, date pills, quoted replies, delivery
// ticks, jump-to-bottom with count, composer with reply/edit bar, and a
// locked-chat gate. Kaidan's C++ ChatController/MessageModel do not exist
// here: `timelineModel` is our MessageModel. Locked chats stay unloadable
// in the model (`MessageState` refuses); the gate renders the blur plus an
// unlock action.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.components as Components
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

Kirigami.ScrollablePage {
    id: page

    signal sendRequested(string chatJid, string body)
    signal navigateBack()

    property string chatJid: ""
    property string chatName: ""
    property bool peerTyping: false
    property bool showBack: false

    title: page.chatName !== "" ? page.chatName : i18nc("@title", "Chat")

    // Tiled timeline backdrop (Kaidan ImageBackground).
    background: Elements.ImageBackground {}

    // First-seen row per day drives the date pills. Model resets (openChat)
    // clear it; delegates are created in row order on first fill.
    property var _firstIndexForDay: ({})
    // Sender/side/day recorded per row so group begin/end (Kaidan
    // ChatMessage.isGroupBegin/isGroupEnd) is computed in QML/JS by
    // comparing with the neighbouring row; the model exposes no such roles.
    property var _rowInfo: ({})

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
        page._rowInfo = ({});
    }

    // True when this row starts a new visual group: a day break, a sender
    // (or side) change, or no recorded neighbour (out-of-order creation).
    function isGroupBegin(index, sender, fromMe, ts) {
        const day = page.dayKey(ts);
        page._rowInfo[index] = {
            sender: sender,
            fromMe: fromMe,
            day: day
        };
        const prev = page._rowInfo[index - 1];
        if (prev === undefined)
            return true;
        return prev.day !== day || prev.sender !== sender || prev.fromMe !== fromMe;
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

        Components.Avatar {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            name: page.chatName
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
            groupBegin: page.isGroupBegin(index, sender, fromMe, ts)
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

        // Jump-to-bottom pill, centred (Kaidan ChatInfo + MessageCounter
        // idiom): pending count plus a go-down affordance.
        QQC2.ItemDelegate {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Kirigami.Units.largeSpacing
            icon.name: "go-down-symbolic"
            text: page._newBelow > 0 ? i18nc("@info", "%1 new messages", page._newBelow) : i18nc("@action:button", "Jump to latest")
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
