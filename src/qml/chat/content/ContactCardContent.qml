// SPDX-License-Identifier: GPL-3.0-or-later
// Contact card (WhatsApp vCard idiom on Kaidan bubble structure): the
// shared contact's name, phone lines parsed from the vCard (`richData`),
// and a note when the card bundles more contacts.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Item {
    id: root
    implicitWidth: cardLayout.implicitWidth
    implicitHeight: cardLayout.implicitHeight

    property string displayName: ""
    // Phone lines from the vCard (`richData.phones`).
    property var phones: []
    // Further bundled contacts beyond the first (`richData.count - 1`).
    property int extraCount: 0
    // Bundled cards (`richData.vcards`: [{name, phones}]); when set
    // each card renders its own name + phone lines (T46 multi-vCard).
    property var vcards: []

    // T54: tapping the card opens that contact's chat (JID derived
    // from the first phone number's digits).
    signal openRequested(string jid)

    function firstPhoneJid() {
        let phone = "";
        if (root.vcards.length > 0 && (root.vcards[0].phones ?? []).length > 0)
            phone = String(root.vcards[0].phones[0]);
        else if (root.phones.length > 0)
            phone = String(root.phones[0]);
        const digits = phone.replace(/[^0-9]/g, "");
        return digits !== "" ? digits + "@s.whatsapp.net" : "";
    }

    ColumnLayout {
        id: cardLayout
        anchors.fill: parent
        spacing: Kirigami.Units.smallSpacing

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Icon {
            Layout.alignment: Qt.AlignTop
            implicitWidth: Kirigami.Units.iconSizes.medium
            implicitHeight: Kirigami.Units.iconSizes.medium
            source: "contact-new"
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font.weight: Font.Medium
                text: root.displayName !== "" ? root.displayName : i18nc("@info", "Contact")
            }

            Repeater {
                model: root.vcards.length > 0 ? root.vcards : []

                delegate: ColumnLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: 0

                    QQC2.Label {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        maximumLineCount: 1
                        font.weight: Font.Medium
                        visible: String(modelData.name ?? "") !== ""
                        text: String(modelData.name ?? "")
                    }

                    Repeater {
                        model: modelData.phones ?? []

                        delegate: QQC2.Label {
                            required property var modelData
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            font: Kirigami.Theme.smallFont
                            color: Kirigami.Theme.disabledTextColor
                            text: String(modelData)
                        }
                    }
                }
            }

            Repeater {
                model: root.vcards.length > 0 ? [] : root.phones

                delegate: QQC2.Label {
                    required property var modelData

                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    font: Kirigami.Theme.smallFont
                    color: Kirigami.Theme.disabledTextColor
                    text: String(modelData)
                }
            }
        }
    }

    QQC2.Label {
        Layout.fillWidth: true
        visible: root.extraCount > 0
        font: Kirigami.Theme.smallFont
        color: Kirigami.Theme.disabledTextColor
        text: i18nc("@info", "+ %1 more contacts", root.extraCount)
    }
    }

    MouseArea {
        objectName: "contactCardTapArea"
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        Accessible.name: i18nc("@info:accessibility", "Open chat with this contact")
        onClicked: {
            const jid = root.firstPhoneJid();
            if (jid !== "")
                root.openRequested(jid);
        }
    }
}
