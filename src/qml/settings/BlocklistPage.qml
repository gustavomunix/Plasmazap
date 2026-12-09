// SPDX-License-Identifier: GPL-3.0-or-later
// Blocked contacts (WhatsApp macOS blocklist): the Task-29
// PrivacyModel blocklist as a name-sorted list. Tapping a row (or
// its unblock button) asks in a dialog first; confirming calls
// PrivacyModel.unblock and the row only leaves the list when the
// model's BlocklistChanged reload lands. The empty state keeps the
// Task-22 stub PlaceholderMessage idiom.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Blocklist")

    PrivacyModel {
        id: nativePrivacyModel
        objectName: "nativePrivacyModel"
    }

    // Probe seam (Task 28 resultsModel idiom): runtime probes
    // substitute a ListModel of blocked rows; null in production.
    property var listModelOverride: null

    // Row awaiting unblock confirmation ("" while no dialog is up).
    property string pendingJid: ""
    property string pendingName: ""

    function requestUnblock(jid, name) {
        page.pendingJid = jid;
        page.pendingName = name;
        unblockDialog.open();
    }

    function confirmUnblock() {
        if (page.pendingJid !== "")
            nativePrivacyModel.unblock(page.pendingJid);
        unblockDialog.close();
    }

    Component.onCompleted: nativePrivacyModel.refreshBlocklist()

    ListView {
        id: list
        objectName: "blocklist"
        anchors.fill: parent
        model: page.listModelOverride !== null ? page.listModelOverride : nativePrivacyModel
        spacing: Kirigami.Units.smallSpacing
        visible: list.count > 0

        delegate: QQC2.ItemDelegate {
            id: row

            required property string jid
            required property string name
            required property string avatarUrl
            required property double blockedTsMs

            width: ListView.view.width
            Accessible.name: i18nc("@info:accessibility", "Unblock %1", name)
            onClicked: page.requestUnblock(jid, name)

            contentItem: RowLayout {
                spacing: Kirigami.Units.largeSpacing

                Elements.Avatar {
                    Layout.alignment: Qt.AlignVCenter
                    // Phone-shaped names (a "+" prefix) would put
                    // digit initials on the fallback circle; show
                    // the person icon instead (ChatDelegate rule).
                    displayName: name.charAt(0) === "+" ? "" : name
                    avatarUrl: row.avatarUrl
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0

                    QQC2.Label {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        maximumLineCount: 1
                        font.weight: Font.Medium
                        text: row.name
                    }

                    QQC2.Label {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        maximumLineCount: 1
                        color: Kirigami.Theme.disabledTextColor
                        font: Kirigami.Theme.smallFont
                        visible: row.blockedTsMs > 0
                        text: row.blockedTsMs > 0 ? i18nc("@info", "Blocked %1", Qt.formatDateTime(new Date(row.blockedTsMs), Qt.SystemLocaleShortDate)) : ""
                    }
                }

                QQC2.ToolButton {
                    icon.name: "im-ban-user"
                    text: i18nc("@action:button", "Unblock")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Unblock %1", row.name)
                    onClicked: page.requestUnblock(row.jid, row.name)
                }
            }
        }
    }

    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 2
        visible: list.count === 0
        icon.name: "im-ban-user"
        text: i18nc("@info", "No blocked contacts")
        explanation: i18nc("@info", "Contacts you block will appear here.")
    }

    Kirigami.Dialog {
        id: unblockDialog
        objectName: "unblockDialog"

        title: i18nc("@title", "Unblock contact?")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 22
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
        // Every close path (cancel, Escape, outside press,
        // confirm) lands here: drop the pending row so no stale
        // JID can be unblocked twice.
        onClosed: {
            page.pendingJid = "";
            page.pendingName = "";
        }

        ColumnLayout {
            width: Kirigami.Units.gridUnit * 18
            spacing: Kirigami.Units.largeSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: page.pendingName !== "" ? i18nc("@info", "Unblock %1? They will be able to send you messages and see your status again.", page.pendingName) : i18nc("@info", "Unblock this contact? They will be able to send you messages and see your status again.")
            }

            RowLayout {
                Layout.fillWidth: true

                Item {
                    Layout.fillWidth: true
                }

                QQC2.Button {
                    text: i18nc("@action:button", "Cancel")
                    onClicked: unblockDialog.close()
                }

                QQC2.Button {
                    text: i18nc("@action:button", "Unblock")
                    icon.name: "im-ban-user"
                    onClicked: page.confirmUnblock()
                }
            }
        }
    }
}
