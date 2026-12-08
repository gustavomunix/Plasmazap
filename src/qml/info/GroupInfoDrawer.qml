// SPDX-FileCopyrightText: 2023 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Group details (Kaidan details/GroupChatDetailsPage structure, WhatsApp
// presentation): a centred header with a large avatar, the subject and the
// description, then FormCard participant and action sections. A page root so
// the file loads on its own (see smoke.sh); the same content is exposed as
// `drawerComponent` for wide layouts, where the chat page assigns an
// instance to `applicationWindow().contextDrawer` (NeoChat Main.qml pattern).
// Note: opening any OverlayDrawer logs one benign DrawerHandle
// `parent.width` warning at creation (Kirigami quirk, also present
// upstream); drawers are never opened by the smoke gate.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

import "../elements" as Elements

Kirigami.Page {
    id: root

    title: i18nc("@title", "Group info")

    property Component drawerComponent: groupDrawer

    // Bound by the chat page once group state lands; empty shows the
    // placeholder so the page loads backend-less (smoke gate).
    property string groupJid: ""
    property string subject: ""
    property string groupDescription: ""
    property string avatarUrl: ""
    property var participants: []

    signal inviteRequested()
    signal addMembersRequested()
    signal settingsRequested()
    signal leaveRequested()
    signal participantSelected(string jid)

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            visible: root.groupJid === ""
            icon.name: "system-users"
            text: i18nc("@info", "No group selected")
            explanation: i18nc("@info", "Open a group chat to see its details.")
        }

        GroupDetailsBody {
            Layout.fillWidth: true
            visible: root.groupJid !== ""
            groupJid: root.groupJid
            subject: root.subject
            groupDescription: root.groupDescription
            avatarUrl: root.avatarUrl
            participants: root.participants
            onInviteRequested: root.inviteRequested()
            onAddMembersRequested: root.addMembersRequested()
            onSettingsRequested: root.settingsRequested()
            onLeaveRequested: root.leaveRequested()
            onParticipantSelected: jid => root.participantSelected(jid)
        }
    }

    Component {
        id: groupDrawer
        Kirigami.OverlayDrawer {
            edge: Qt.RightEdge
            contentItem: Kirigami.ScrollablePage {
                GroupDetailsBody {
                    groupJid: root.groupJid
                    subject: root.subject
                    groupDescription: root.groupDescription
                    avatarUrl: root.avatarUrl
                    participants: root.participants
                    onInviteRequested: root.inviteRequested()
                    onAddMembersRequested: root.addMembersRequested()
                    onSettingsRequested: root.settingsRequested()
                    onLeaveRequested: root.leaveRequested()
                    onParticipantSelected: jid => root.participantSelected(jid)
                }
            }
        }
    }

    // Shared header + participant/action sections (Kaidan
    // GroupChatDetailsHeader/GroupChatDetailsContent structure).
    component GroupDetailsBody: ColumnLayout {
        id: body

        property string groupJid: ""
        property string subject: ""
        property string groupDescription: ""
        property string avatarUrl: ""
        property var participants: []

        signal inviteRequested()
        signal addMembersRequested()
        signal settingsRequested()
        signal leaveRequested()
        signal participantSelected(string jid)

        Elements.Avatar {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 5
            Layout.preferredHeight: Kirigami.Units.gridUnit * 5
            Layout.topMargin: Kirigami.Units.largeSpacing
            avatarUrl: body.avatarUrl
            displayName: body.subject
            isGroup: true
        }

        Kirigami.Heading {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            maximumLineCount: 2
            wrapMode: Text.Wrap
            level: 2
            text: body.subject !== "" ? body.subject : body.groupJid
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: body.groupDescription !== ""
            text: body.groupDescription
        }

        FormCard.FormHeader {
            title: i18nc("@title:group", "Actions")
        }

        FormCard.FormCard {
            FormCard.FormButtonDelegate {
                text: i18nc("@action:button", "Invite via link")
                description: i18nc("@info", "Copy or share the group invite link")
                icon.name: "document-send"
                onClicked: body.inviteRequested()
            }
            FormCard.FormButtonDelegate {
                text: i18nc("@action:button", "Add members")
                icon.name: "list-add"
                onClicked: body.addMembersRequested()
            }
            FormCard.FormButtonDelegate {
                text: i18nc("@action:button", "Group settings")
                icon.name: "settings-configure"
                onClicked: body.settingsRequested()
            }
        }

        FormCard.FormHeader {
            title: i18nc("@title:group", "Participants (%1)", body.participants.length)
        }

        FormCard.FormCard {
            Repeater {
                model: body.participants
                delegate: FormCard.FormButtonDelegate {
                    required property var modelData
                    required property int index
                    text: modelData.name !== undefined && modelData.name !== "" ? modelData.name : modelData.jid
                    description: modelData.role === "admin" || modelData.role === "superadmin"
                        ? i18nc("@info", "Admin")
                        : i18nc("@info", "Member")
                    icon.name: "view-pim-contacts"
                    onClicked: body.participantSelected(modelData.jid)
                }
            }
        }

        FormCard.FormCard {
            FormCard.FormButtonDelegate {
                text: i18nc("@action:button", "Leave group")
                icon.name: "application-exit"
                onClicked: body.leaveRequested()
            }
        }
    }
}
