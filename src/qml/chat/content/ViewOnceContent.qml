// SPDX-License-Identifier: GPL-3.0-or-later
// View-once placeholder (WhatsApp view-once idiom): before opening, a
// preview with an Open button riding `openRequested` (the bridge lot
// consumes the row exactly once, like `mediaDownloadRequested`); after
// opening, a plain "Opened" placeholder — the bytes are gone.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: root

    // Inner timeline kind ("image", "video", "text", …) for the label.
    property string innerKind: ""
    // True once the row was consumed (body cleared by the store).
    property bool opened: false

    signal openRequested()

    spacing: Kirigami.Units.smallSpacing

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Icon {
            Layout.alignment: Qt.AlignVCenter
            implicitWidth: Kirigami.Units.iconSizes.medium
            implicitHeight: Kirigami.Units.iconSizes.medium
            source: root.innerKind === "video" ? "video-x-generic" : (root.innerKind === "audio" ? "audio-x-generic" : "view-preview")
        }

        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            color: Kirigami.Theme.disabledTextColor
            text: {
                if (root.opened)
                    return i18nc("@info", "Opened — view-once messages can only be viewed once");
                if (root.innerKind === "image")
                    return i18nc("@info", "Photo — view once");
                if (root.innerKind === "video")
                    return i18nc("@info", "Video — view once");
                return i18nc("@info", "View-once message");
            }
        }
    }

    QQC2.Button {
        Layout.fillWidth: true
        visible: !root.opened
        text: i18nc("@action:button", "Open")
        Accessible.name: i18nc("@action:button", "Open view-once message")
        onClicked: root.openRequested()
    }
}
