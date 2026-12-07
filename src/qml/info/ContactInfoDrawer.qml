// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Contact details live here once chats carry contact data (phase P4).
// A page root so the file loads on its own (see smoke.sh); the same content
// is exposed as `drawerComponent` for wide layouts, where the chat page
// assigns an instance to `applicationWindow().contextDrawer` (NeoChat Main.qml
// pattern, phase L4b). Note: opening any OverlayDrawer logs one benign
// DrawerHandle `parent.width` warning at creation (Kirigami quirk, also
// present upstream); drawers are never opened by the smoke gate.
Kirigami.Page {
    id: root

    title: i18nc("@title", "Contact info")

    property Component drawerComponent: contactDrawer

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "user-identity"
            text: i18nc("@info", "No contact details yet")
            explanation: i18nc("@info", "Contact details arrive in phase P4.")
        }
    }

    Component {
        id: contactDrawer
        Kirigami.OverlayDrawer {
            edge: Qt.RightEdge
            ColumnLayout {
                anchors.fill: parent
                Kirigami.PlaceholderMessage {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignHCenter
                    icon.name: "user-identity"
                    text: i18nc("@info", "No contact details yet")
                    explanation: i18nc("@info", "Contact details arrive in phase P4.")
                }
            }
        }
    }
}
