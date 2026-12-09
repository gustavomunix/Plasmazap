// SPDX-License-Identifier: GPL-3.0-or-later
// Channels (newsletters) section (WhatsApp macOS channels presentation on
// Kaidan roster rows): the subscribed list over `NewsletterModel`, a
// discover-by-ID field that follows a channel, and a create dialog for
// channels owned by the user. Rows follow Kaidan `RosterItemDelegate`
// spacing (gridUnit*2.5 avatar, Heading level 4 name, one-line preview,
// small light date at 0.95) with the channel's subscriber count on the
// preview line. Opening a row shows the read-only `ChannelPage` in place
// of the list (back returns here) and also emits `channelOpened`, the
// shell-facing signal the ReadyPage routing consumes.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements
import "../chats/ChatTime.js" as ChatTime

Kirigami.Page {
    id: page

    signal channelOpened(string jid)

    // JID of the channel shown in place of the list; "" shows the list.
    property string openedJid: ""

    title: i18nc("@title", "Channels")
    padding: 0

    NewsletterModel {
        id: channelModel
        objectName: "channelModel"
    }

    Component.onCompleted: channelModel.refresh()

    // The model carries bare IDs as `@newsletter` JIDs already; a bare
    // numeric ID typed into the discover field gets the suffix, a full
    // JID is used as typed. (No metadata-preview invokable exists on the
    // model, so follow goes straight to the backend join.)
    function normalizedJid(text) {
        const typed = text.trim();
        if (typed === "")
            return "";
        return typed.indexOf("@") >= 0 ? typed : typed + "@newsletter";
    }

    // WhatsApp row date column (ChatTime buckets, same strings as the
    // chat list): today HH:mm, Yesterday, short weekday, short date.
    function chatTime(tsMs) {
        const ts = tsMs / 1000;
        const day = new Date(tsMs);
        switch (ChatTime.dateKind(ts, Date.now())) {
        case 1:
            return Qt.formatTime(day, Qt.LocaleShortFormat);
        case 2:
            return i18nc("@info", "Yesterday");
        case 3:
            return Qt.formatDate(day, "ddd");
        case 4:
            return Qt.formatDate(day, Qt.LocaleShortDate);
        default:
            return "";
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // Header block (hidden while a channel is open): create action
        // plus the discover-by-ID follow field.
        ColumnLayout {
            Layout.fillWidth: true
            visible: page.openedJid === ""
            spacing: Kirigami.Units.smallSpacing
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Heading {
                    Layout.fillWidth: true
                    level: 3
                    elide: Text.ElideRight
                    text: i18nc("@title", "Channels")
                }

                QQC2.ToolButton {
                    icon.name: "list-add"
                    text: i18nc("@action:button", "Create channel")
                    display: QQC2.AbstractButton.TextBesideIcon
                    Accessible.name: i18nc("@info:accessibility", "Create a new channel")
                    QQC2.ToolTip.text: i18nc("@info:tooltip", "Create a new channel")
                    QQC2.ToolTip.visible: hovered
                    onClicked: {
                        createDialog.editJid = "";
                        createDialog.channelName = "";
                        createDialog.channelDescription = "";
                        createDialog.open();
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                QQC2.TextField {
                    id: discoverField
                    Layout.fillWidth: true
                    placeholderText: i18nc("@info:placeholder", "Channel ID")
                    Accessible.name: i18nc("@info:accessibility", "Channel ID to follow")
                    onAccepted: followButton.clicked()
                }

                QQC2.Button {
                    id: followButton
                    icon.name: "news-subscribe"
                    text: i18nc("@action:button", "Follow")
                    enabled: discoverField.text.trim() !== ""
                    Accessible.name: i18nc("@info:accessibility", "Follow channel by ID")
                    onClicked: {
                        channelModel.follow(page.normalizedJid(discoverField.text));
                        discoverField.clear();
                    }
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.disabledTextColor
                text: i18nc("@info", "Enter a channel ID to follow it.")
            }
        }

        ListView {
            id: channelList
            objectName: "channelList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: page.openedJid === ""
            model: channelModel
            currentIndex: -1
            // The row keeps its state in required properties, so delegates
            // can be pooled; buffer a screenful each way (ChatListPage).
            reuseItems: true
            cacheBuffer: Kirigami.Units.gridUnit * 20

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: channelList.count === 0
                icon.name: "news-subscribe"
                text: i18nc("@info", "No channels yet")
                explanation: i18nc("@info", "Follow a channel by its ID above, or create your own channel.")
            }

            delegate: QQC2.ItemDelegate {
                required property string jid
                required property string name
                required property string description
                required property int subscriberCount
                required property string avatarUrl
                required property string role
                required property double lastTsMs
                required property string preview
                required property var model
                required property int index

                width: channelList.width
                highlighted: ListView.isCurrentItem
                Accessible.name: name !== "" ? name : jid

                onClicked: {
                    channelList.currentIndex = index;
                    channelPage.channelJid = jid;
                    channelPage.channelName = name;
                    channelPage.channelDescription = description;
                    channelPage.channelAvatarUrl = avatarUrl;
                    channelPage.subscriberCount = subscriberCount;
                    channelPage.channelRole = role;
                    channelPage.following = true;
                    page.openedJid = jid;
                    page.channelOpened(jid);
                }

                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    Elements.Avatar {
                        Layout.alignment: Qt.AlignVCenter
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                        avatarUrl: model.avatarUrl ?? ""
                        displayName: model.name ?? ""
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter
                        spacing: Kirigami.Units.smallSpacing

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Kirigami.Units.smallSpacing

                            Kirigami.Heading {
                                Layout.fillWidth: true
                                level: 4
                                elide: Text.ElideRight
                                maximumLineCount: 1
                                text: model.name !== "" ? model.name : model.jid
                            }

                            QQC2.Label {
                                Layout.maximumWidth: Math.max(Kirigami.Units.gridUnit * 3, channelList.width * 0.4)
                                horizontalAlignment: Text.AlignRight
                                elide: Text.ElideRight
                                color: Kirigami.Theme.disabledTextColor
                                font.weight: Font.Light
                                font.pixelSize: Kirigami.Theme.defaultFont.pixelSize * 0.95
                                text: page.chatTime(model.lastTsMs)
                            }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Kirigami.Units.smallSpacing

                            QQC2.Label {
                                Layout.fillWidth: true
                                elide: Text.ElideRight
                                maximumLineCount: 1
                                wrapMode: Text.NoWrap
                                color: (model.preview ?? "") !== "" ? Kirigami.Theme.textColor : Kirigami.Theme.disabledTextColor
                                font.weight: Font.Light
                                font.italic: (model.preview ?? "") === "" && (model.description ?? "") === ""
                                text: (model.preview ?? "") !== "" ? model.preview : ((model.description ?? "") !== "" ? model.description : i18nc("@info", "No posts yet"))
                            }

                            QQC2.Label {
                                visible: model.subscriberCount > 0
                                elide: Text.ElideRight
                                color: Kirigami.Theme.disabledTextColor
                                font: Kirigami.Theme.smallFont
                                text: model.subscriberCount === 1 ? i18nc("@info", "1 subscriber") : i18nc("@info", "%1 subscribers", model.subscriberCount)
                            }
                        }
                    }
                }
            }
        }

        ChannelPage {
            id: channelPage
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: page.openedJid !== ""
            showBackButton: true
            onReturnToListRequested: page.openedJid = ""
            onUnfollowRequested: page.openedJid = ""
        }
    }

    ChannelDialog {
        id: createDialog
        onSaveRequested: (savedJid, savedName, savedDescription) => channelModel.create(savedName, savedDescription)
    }
}
