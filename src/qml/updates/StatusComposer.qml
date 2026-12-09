// SPDX-License-Identifier: GPL-3.0-or-later
// Status composer (Task 24): Kirigami.Dialog with a text mode (body,
// protocol background swatches, protocol font picker, preview canvas)
// and a media mode (file dialog, caption). Posting goes through
// StatusModel.postText / postImage / postVideo; a picked file first
// rides uploadMediaForStatus into the media cache and the resulting
// media id lands in uploaded_media_id, which the poll below turns into
// the post. Privacy is gated to "contacts" for now: the restricted
// audience modes (denylist/allowlist) resolve against the persisted
// audience list, which no UI can edit yet — offering them would post
// to an empty or stale audience silently (Task 24 review).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.Dialog {
    id: composer

    // StatusModel (or a probe fake with the same invokables).
    property var statusModel: null

    property string mode: "text"
    property string mediaPath: ""
    property string mediaName: ""
    property string mediaKind: ""
    property string mediaMime: ""
    property bool awaitingUpload: false
    // Wall-clock start of the pending upload (timeout guard; mirrors
    // the Rust UPLOAD_TIMEOUT in StatusModel).
    property double awaitingSinceMs: 0
    readonly property int uploadTimeoutMs: 180000
    property string uploadError: ""
    property int selectedBackground: 0

    // COLOUR EXCEPTION (brief): status text backgrounds are protocol
    // ARGB values the phone renders, not theme colours — these literal
    // swatches (and the preview canvas text on them) are the one place
    // hardcoded colours are correct. All surrounding chrome stays on
    // Kirigami.Theme roles.
    readonly property var backgrounds: [0xFF1E6E4F, 0xFF128C7E, 0xFF075E54, 0xFF1F2C34, 0xFF3B4A5A, 0xFF6B3FA0, 0xFFA61C5C, 0xFF8A6D1F]
    // Protocol FontType numbers (backend font_from_int): unknown values
    // fall back to SYSTEM phone-side.
    readonly property var fontValues: [0, 1, 2, 6, 7, 8, 9, 10]
    readonly property var fontLabels: [
        i18nc("@option", "Default"),
        i18nc("@option", "System text"),
        i18nc("@option", "Script"),
        i18nc("@option", "Bold"),
        i18nc("@option", "Morning Breeze"),
        i18nc("@option", "Calistoga"),
        i18nc("@option", "Exo 2"),
        i18nc("@option", "Courier Prime")
    ]
    // Preview-only generic families (the phone renders the real fonts).
    readonly property var fontFamilies: ["Sans Serif", "Sans Serif", "Cursive", "Sans Serif", "Serif", "Serif", "Sans Serif", "Monospace"]
    // Gated to "contacts" until an audience picker can edit the
    // persisted list (see header comment): denylist/allowlist stay
    // unselectable rather than posting to nobody.
    readonly property var privacyValues: ["contacts"]
    readonly property var privacyLabels: [
        i18nc("@option", "My contacts")
    ]

    readonly property bool canPost: composer.mode === "text" ? bodyField.text.trim() !== "" : composer.mediaPath !== "" && !composer.awaitingUpload

    title: i18nc("@title", "Add status update")
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 26
    maximumWidth: preferredWidth
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
    onClosed: {
        // Abandon a still-pending upload on both sides so a late
        // completion cannot settle a later, unrelated post.
        if (composer.awaitingUpload)
            composer.cancelUpload();
        composer.awaitingUpload = false;
    }

    function argbColor(argb) {
        const hex = (argb >>> 0).toString(16).padStart(8, "0");
        return "#" + hex;
    }

    function privacyValue() {
        return composer.privacyValues[privacyCombo.currentIndex] ?? "contacts";
    }

    function postTextNow() {
        if (!composer.statusModel || typeof composer.statusModel.postText !== "function")
            return;
        composer.statusModel.postText(bodyField.text, composer.backgrounds[composer.selectedBackground], composer.fontValues[fontCombo.currentIndex], composer.privacyValue());
    }

    function classify(url) {
        const lower = url.toLowerCase();
        const table = {
            ".jpg": ["image", "image/jpeg"],
            ".jpeg": ["image", "image/jpeg"],
            ".png": ["image", "image/png"],
            ".webp": ["image", "image/webp"],
            ".gif": ["image", "image/gif"],
            ".mp4": ["video", "video/mp4"],
            ".mov": ["video", "video/quicktime"],
            ".webm": ["video", "video/webm"]
        };
        for (const ext in table) {
            if (lower.endsWith(ext))
                return { "kind": table[ext][0], "mime": table[ext][1] };
        }
        return null;
    }

    function startUpload() {
        composer.uploadError = "";
        if (!composer.statusModel || typeof composer.statusModel.uploadMediaForStatus !== "function") {
            composer.uploadError = i18nc("@info", "Media upload is not available yet.");
            return;
        }
        composer.awaitingUpload = true;
        composer.awaitingSinceMs = Date.now();
        composer.statusModel.uploadMediaForStatus(composer.mediaPath, composer.mediaKind, composer.mediaMime);
        composer.checkUpload();
    }

    function cancelUpload() {
        if (composer.statusModel && typeof composer.statusModel.cancelStatusUpload === "function")
            composer.statusModel.cancelStatusUpload();
    }

    function failUpload(message) {
        composer.awaitingUpload = false;
        composer.uploadError = message;
        composer.cancelUpload();
    }

    function checkUpload() {
        if (!composer.awaitingUpload || !composer.statusModel)
            return;
        // The actor can early-return without emitting any delta (no
        // account ready): without this bound the poll spins forever.
        if (composer.awaitingSinceMs > 0 && Date.now() - composer.awaitingSinceMs > composer.uploadTimeoutMs) {
            composer.failUpload(i18nc("@info", "Upload timed out. Try again."));
            return;
        }
        // Rust qproperties are snake_case verbatim (uploaded_media_id /
        // upload_pending); the camelCase fallback only serves probe fakes.
        const mediaId = composer.statusModel.uploaded_media_id ?? composer.statusModel.uploadedMediaId ?? "";
        if (mediaId !== "") {
            composer.awaitingUpload = false;
            composer.postMedia(mediaId);
        } else if ((composer.statusModel.upload_pending ?? composer.statusModel.uploadPending) === false) {
            composer.failUpload(i18nc("@info", "Could not upload the selected file."));
        }
    }

    function postMedia(mediaId) {
        const caption = captionField.text;
        if (composer.mediaKind === "video") {
            if (typeof composer.statusModel.postVideo === "function")
                composer.statusModel.postVideo(mediaId, caption, composer.privacyValue());
        } else if (typeof composer.statusModel.postImage === "function") {
            composer.statusModel.postImage(mediaId, caption, composer.privacyValue());
        }
        composer.close();
        composer.resetForm();
    }

    function submit() {
        composer.uploadError = "";
        if (composer.mode === "text") {
            composer.postTextNow();
            composer.close();
            composer.resetForm();
        } else {
            composer.startUpload();
        }
    }

    function resetForm() {
        bodyField.text = "";
        captionField.text = "";
        composer.mediaPath = "";
        composer.mediaName = "";
        composer.mediaKind = "";
        composer.mediaMime = "";
        composer.awaitingUpload = false;
        composer.awaitingSinceMs = 0;
        composer.uploadError = "";
        composer.selectedBackground = 0;
        fontCombo.currentIndex = 0;
        privacyCombo.currentIndex = 0;
        composer.mode = "text";
    }

    Timer {
        interval: 200
        repeat: true
        running: composer.awaitingUpload && composer.visible
        onTriggered: {
            // Drive the model's flush (settles completion and the
            // Rust-side timeout) even when no new delta arrived.
            if (composer.statusModel && typeof composer.statusModel.refreshNow === "function")
                composer.statusModel.refreshNow();
            composer.checkUpload();
        }
    }

    FileDialog {
        id: mediaDialog

        title: i18nc("@title", "Attach a photo or video")
        fileMode: FileDialog.OpenFile
        nameFilters: [i18nc("@info", "Media files") + " (*.jpg *.jpeg *.png *.webp *.gif *.mp4 *.mov *.webm)"]
        onAccepted: {
            const url = selectedFile.toString();
            const info = composer.classify(url);
            if (!info) {
                composer.uploadError = i18nc("@info", "Unsupported media type.");
                return;
            }
            composer.mediaKind = info.kind;
            composer.mediaMime = info.mime;
            composer.mediaPath = decodeURIComponent(url.replace(/^file:\/\//, ""));
            composer.mediaName = composer.mediaPath.split("/").pop();
            composer.uploadError = "";
        }
    }

    ColumnLayout {
        width: Kirigami.Units.gridUnit * 24
        spacing: Kirigami.Units.largeSpacing

        // Mode switch: text status vs photo/video status.
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.ToolButton {
                checkable: true
                checked: composer.mode === "text"
                icon.name: "insert-text-symbolic"
                text: i18nc("@action:button", "Text")
                display: QQC2.AbstractButton.TextBesideIcon
                Accessible.name: i18nc("@info:accessibility", "Text status")
                onClicked: composer.mode = "text"
            }

            QQC2.ToolButton {
                checkable: true
                checked: composer.mode === "media"
                icon.name: "camera-video-symbolic"
                text: i18nc("@action:button", "Photo or video")
                display: QQC2.AbstractButton.TextBesideIcon
                Accessible.name: i18nc("@info:accessibility", "Photo or video status")
                onClicked: composer.mode = "media"
            }
        }

        // Text mode: preview canvas on the chosen protocol background.
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            visible: composer.mode === "text"

            Rectangle {
                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit * 8
                radius: Kirigami.Units.smallSpacing * 2.5
                color: composer.argbColor(composer.backgrounds[composer.selectedBackground])

                QQC2.Label {
                    anchors.centerIn: parent
                    width: parent.width - Kirigami.Units.largeSpacing * 4
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    maximumLineCount: 5
                    elide: Text.ElideRight
                    // White on the protocol canvas (colour exception above).
                    color: "#ffffff"
                    font.family: composer.fontFamilies[fontCombo.currentIndex] ?? ""
                    font.weight: composer.fontValues[fontCombo.currentIndex] === 6 ? Font.Bold : Font.Normal
                    font.pixelSize: Kirigami.Theme.defaultFont.pixelSize * 1.5
                    text: bodyField.text
                }
            }

            QQC2.TextArea {
                id: bodyField
                objectName: "statusBodyField"

                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit * 4
                wrapMode: Text.Wrap
                placeholderText: i18nc("@info:placeholder", "Type a status…")
                Accessible.name: i18nc("@info:accessibility", "Status text")
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Repeater {
                    model: composer.backgrounds

                    delegate: QQC2.ToolButton {
                        id: swatch

                        required property var modelData
                        required property int index

                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 2
                        checkable: true
                        checked: composer.selectedBackground === index
                        Accessible.name: i18nc("@info:accessibility", "Status background %1", index + 1)
                        background: Rectangle {
                            radius: Kirigami.Units.smallSpacing
                            color: composer.argbColor(swatch.modelData)
                            border.width: swatch.checked ? 2 : 1
                            border.color: swatch.checked ? Kirigami.Theme.focusColor : Kirigami.Theme.disabledTextColor
                        }
                        onClicked: composer.selectedBackground = index
                    }
                }

                Item {
                    Layout.fillWidth: true
                }

                QQC2.Label {
                    text: i18nc("@label", "Font")
                }

                QQC2.ComboBox {
                    id: fontCombo

                    Layout.preferredWidth: Kirigami.Units.gridUnit * 9
                    model: composer.fontLabels
                    Accessible.name: i18nc("@info:accessibility", "Status font")
                }
            }
        }

        // Media mode: attach via file dialog, optional caption.
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            visible: composer.mode === "media"

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                QQC2.ToolButton {
                    icon.name: "folder-pictures"
                    text: i18nc("@action:button", "Attach photo or video")
                    display: QQC2.AbstractButton.TextBesideIcon
                    Accessible.name: i18nc("@info:accessibility", "Attach a photo or video")
                    onClicked: mediaDialog.open()
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    color: Kirigami.Theme.disabledTextColor
                    text: composer.mediaName !== "" ? composer.mediaName : i18nc("@info", "No media attached")
                }

                QQC2.BusyIndicator {
                    running: composer.awaitingUpload
                    visible: composer.awaitingUpload
                    Accessible.name: i18nc("@info:accessibility", "Uploading media")
                }
            }

            QQC2.TextField {
                id: captionField

                Layout.fillWidth: true
                placeholderText: i18nc("@info:placeholder", "Add a caption (optional)")
                Accessible.name: i18nc("@info:accessibility", "Status caption")
            }
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: composer.uploadError !== ""
            text: composer.uploadError
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                text: i18nc("@label", "Who can see this")
            }

            QQC2.ComboBox {
                id: privacyCombo

                Layout.fillWidth: true
                model: composer.privacyLabels
                Accessible.name: i18nc("@info:accessibility", "Status privacy")
            }
        }

        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            font: Kirigami.Theme.smallFont
            color: Kirigami.Theme.disabledTextColor
            text: i18nc("@info", "Restricted audiences are not available yet: new statuses are visible to your contacts.")
        }

        Kirigami.Separator {
            Layout.fillWidth: true
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            Item {
                Layout.fillWidth: true
            }

            QQC2.Button {
                icon.name: "dialog-cancel"
                text: i18nc("@action:button", "Cancel")
                Accessible.name: i18nc("@info:accessibility", "Cancel status")
                onClicked: composer.close()
            }

            QQC2.Button {
                icon.name: "dialog-ok"
                text: i18nc("@action:button", "Post")
                highlighted: true
                enabled: composer.canPost
                Accessible.name: i18nc("@info:accessibility", "Post status")
                onClicked: composer.submit()
            }
        }
    }
}
