// SPDX-License-Identifier: GPL-3.0-or-later
// Document bubble (Kaidan File structure): a file chip with the name,
// a humanized size, download progress while the Task 11 transfer runs,
// and an open affordance once cached.
import QtQuick
import QtQuick.Layouts
import QtQuick.Dialogs
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Item {
    id: root

    // Display name (the message body doubles as the file name).
    property string fileName: ""
    // Byte size from the index (0 when unknown).
    property int mediaSize: 0
    property int mediaProgress: -1
    // Whether the `file://` copy is on disk (drives open vs download).
    property bool cached: false
    // Separate caption line (shown only when it differs from the name).
    property string caption: ""
    // Local `file://` URL for save-as/reveal actions.
    property string mediaUrl: ""

    signal saveAsRequested(string fromUrl, string toUrl)

    signal downloadRequested()
    signal openRequested()

    readonly property bool busy: !root.cached && root.mediaProgress >= 0

    function prettySize(bytes) {
        if (bytes < 1024)
            return i18nc("@info", "%1 B", bytes);
        if (bytes < 1024 * 1024)
            return i18nc("@info", "%1 KB", Math.round(bytes / 1024));
        return i18nc("@info", "%1 MB", (bytes / (1024 * 1024)).toFixed(1));
    }

    implicitWidth: Kirigami.Units.gridUnit * 12
    implicitHeight: chip.implicitHeight

    Accessible.name: root.fileName !== "" ? i18nc("@info:accessibility", "File: %1", root.fileName) : i18nc("@info:accessibility", "File")

    RowLayout {
        id: chip
        anchors.left: parent.left
        anchors.right: parent.right
        spacing: Kirigami.Units.smallSpacing

        Rectangle {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            radius: Kirigami.Units.smallSpacing
            color: Kirigami.Theme.alternateBackgroundColor

            Kirigami.Icon {
                anchors.centerIn: parent
                width: Kirigami.Units.iconSizes.medium
                height: Kirigami.Units.iconSizes.medium
                source: "document-new"
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideMiddle
                maximumLineCount: 1
                font.weight: Font.Medium
                text: root.fileName !== "" ? root.fileName : i18nc("@info", "Document")
            }

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                maximumLineCount: 1
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.disabledTextColor
                text: {
                    if (root.busy)
                        return i18nc("@info", "Downloading… %1%", root.mediaProgress);
                    if (root.mediaSize > 0)
                        return root.prettySize(root.mediaSize);
                    return root.cached ? i18nc("@info", "Downloaded") : i18nc("@info", "Not downloaded");
                }
            }

            QQC2.Label {
                objectName: "fileCaption"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                visible: root.caption !== "" && root.caption !== root.fileName
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.disabledTextColor
                text: root.caption
            }

            QQC2.ProgressBar {
                Layout.fillWidth: true
                from: 0
                to: 100
                value: root.mediaProgress
                visible: root.busy
                Accessible.name: i18nc("@info:accessibility", "Download progress: %1 percent", root.mediaProgress)
            }
        }

        QQC2.ToolButton {
            objectName: "fileSaveAs"
            icon.name: "document-save-as"
            text: i18nc("@action:button", "Save as")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: text
            visible: root.cached && !root.busy
            onClicked: saveDialog.open()
        }

        QQC2.ToolButton {
            objectName: "fileReveal"
            icon.name: "folder-open"
            text: i18nc("@action:button", "Show in folder")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: text
            visible: root.cached && !root.busy
            onClicked: {
                const u = root.mediaUrl;
                const at = u.lastIndexOf("/");
                if (at > 0)
                    Qt.openUrlExternally(u.slice(0, at + 1));
            }
        }

        FileDialog {
            id: saveDialog
            title: i18nc("@title", "Save file as")
            fileMode: FileDialog.SaveFile
            selectedFile: {
                const u = root.mediaUrl;
                const at = u.lastIndexOf("/");
                return at >= 0 ? u.slice(at + 1) : u;
            }
            onAccepted: root.saveAsRequested(root.mediaUrl, selectedFile.toString())
        }

        QQC2.ToolButton {
            icon.name: root.cached ? "view-fullscreen" : "download"
            text: root.cached ? i18nc("@action:button", "Open file") : i18nc("@action:button", "Download file")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: text
            visible: !root.busy
            onClicked: {
                if (root.cached)
                    root.openRequested();
                else
                    root.downloadRequested();
            }
        }
    }
}
