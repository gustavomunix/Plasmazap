// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Group members with roles (Kaidan GroupChatDetailsContent participants
// section structure): a searchable list where admins can promote, demote or
// remove members, plus an add entry. Presentational: every action is a
// signal; a later lot wires them to Command::GroupMutate.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

import "../elements" as Elements

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Participants")

    property string groupJid: ""
    property var members: []
    // Set by the chat page for admin groups; without it the actions hide.
    property bool isAdmin: false

    signal addRequested()
    signal promoteRequested(string jid)
    signal demoteRequested(string jid)
    signal removeRequested(string jid)
    signal participantSelected(string jid)

    FormCard.FormCard {
        FormCard.FormTextFieldDelegate {
            id: searchField
            label: i18nc("@label", "Search members")
            placeholderText: i18nc("@info:placeholder", "Name or number")
            Accessible.name: i18nc("@info:accessibility", "Search members")
        }
    }

    Kirigami.PlaceholderMessage {
        Layout.fillWidth: true
        visible: filteredMembers.length === 0
        icon.name: "system-users"
        text: i18nc("@info", "No members found")
    }

    property var filteredMembers: members.filter(member => {
        const needle = searchField.text.trim().toLowerCase();
        if (needle === "")
            return true;
        const name = (member.name ?? "").toLowerCase();
        return name.includes(needle) || member.jid.toLowerCase().includes(needle);
    })

    FormCard.FormCard {
        visible: filteredMembers.length > 0
        Repeater {
            model: filteredMembers
            delegate: FormCard.AbstractFormDelegate {
                required property var modelData
                required property int index
                background: null
                contentItem: RowLayout {
                    Elements.Avatar {
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 2
                        displayName: modelData.name ?? ""
                        isGroup: false
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        QQC2.Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            text: (modelData.name ?? "") !== "" ? modelData.name : modelData.jid
                        }
                        QQC2.Label {
                            color: Kirigami.Theme.disabledTextColor
                            font: Kirigami.Theme.smallFont
                            text: modelData.role === "admin" || modelData.role === "superadmin"
                                ? i18nc("@info", "Admin")
                                : i18nc("@info", "Member")
                        }
                    }
                    QQC2.ToolButton {
                        visible: page.isAdmin && modelData.role !== "admin" && modelData.role !== "superadmin"
                        icon.name: "document-edit"
                        Accessible.name: i18nc("@action:button", "Make admin")
                        onClicked: page.promoteRequested(modelData.jid)
                    }
                    QQC2.ToolButton {
                        visible: page.isAdmin && (modelData.role === "admin")
                        icon.name: "edit-undo"
                        Accessible.name: i18nc("@action:button", "Remove admin rights")
                        onClicked: page.demoteRequested(modelData.jid)
                    }
                    QQC2.ToolButton {
                        visible: page.isAdmin
                        icon.name: "edit-delete"
                        Accessible.name: i18nc("@action:button", "Remove from group")
                        onClicked: page.removeRequested(modelData.jid)
                    }
                }
                onClicked: page.participantSelected(modelData.jid)
            }
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: page.isAdmin
        FormCard.FormButtonDelegate {
            text: i18nc("@action:button", "Add members")
            icon.name: "contact-new"
            onClicked: page.addRequested()
        }
    }
}
