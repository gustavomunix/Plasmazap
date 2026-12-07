// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Group details live here once group state lands (phase P4).
// A page root so the file loads on its own (see smoke.sh); the same content
// is exposed as `drawerComponent` for wide layouts, where the chat page
// assigns an instance to `applicationWindow().contextDrawer` (NeoChat Main.qml
// pattern, phase L4b). Note: opening any OverlayDrawer logs one benign
// DrawerHandle `parent.width` warning at creation (Kirigami quirk, also
// present upstream); drawers are never opened by the smoke gate.
Kirigami.Page {
    id: root

    title: i18nc("@title", "Group info")

    property Component drawerComponent: groupDrawer

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "system-users"
            text: i18nc("@info", "No group details yet")
            explanation: i18nc("@info", "Group details arrive in phase P4.")
        }
    }

    Component {
        id: groupDrawer
        Kirigami.OverlayDrawer {
            edge: Qt.RightEdge
            ColumnLayout {
                anchors.fill: parent
                Kirigami.PlaceholderMessage {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignHCenter
                    icon.name: "system-users"
                    text: i18nc("@info", "No group details yet")
                    explanation: i18nc("@info", "Group details arrive in phase P4.")
                }
            }
        }
    }
}
