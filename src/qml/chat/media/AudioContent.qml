// SPDX-License-Identifier: GPL-3.0-or-later
// Voice-note / audio bubble (Kaidan MediaPlayerControl structure):
// play/pause, seek slider and elapsed/total time over a QtMultimedia
// player that only exists while the local copy is cached. Remote rows
// show a download affordance with the indexed length.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import QtMultimedia as Multimedia
import org.kde.kirigami as Kirigami

Item {
    id: root

    // `file://` local copy ("" until `MediaReady`).
    property string mediaUrl: ""
    property int mediaProgress: -1
    // Track length in seconds from the index (0 when unknown).
    property int mediaDuration: 0

    signal downloadRequested()

    readonly property bool cached: root.mediaUrl !== ""
    readonly property bool busy: !root.cached && root.mediaProgress >= 0
    readonly property bool playing: playerLoader.item !== null && playerLoader.item.playing

    function prettyDuration(totalSecs) {
        const total = Math.max(0, Math.floor(totalSecs));
        const m = Math.floor(total / 60);
        const s = total % 60;
        return m + ":" + (s < 10 ? "0" + s : s);
    }

    implicitWidth: Kirigami.Units.gridUnit * 12
    implicitHeight: voiceRow.implicitHeight + Kirigami.Units.smallSpacing * 2

    Accessible.name: i18nc("@info:accessibility", "Voice message")

    // The player only exists for cached rows: no source, no object, so
    // an uncached row can never log backend warnings.
    Loader {
        id: playerLoader
        active: root.cached
        sourceComponent: Multimedia.MediaPlayer {
            id: player
            readonly property bool playing: playbackState === Multimedia.MediaPlayer.PlayingState
            source: root.mediaUrl
            audioOutput: Multimedia.AudioOutput {}
            onPlaybackStateChanged: {
                if (playbackState === Multimedia.MediaPlayer.StoppedState)
                    position = 0;
            }
        }
    }

    // Download affordance for remote rows.
    QQC2.ToolButton {
        anchors.centerIn: parent
        icon.name: "download"
        text: i18nc("@action:button", "Download voice message")
        display: QQC2.AbstractButton.IconOnly
        Accessible.name: i18nc("@action:button", "Download voice message")
        visible: !root.cached && !root.busy
        background: Rectangle {
            radius: width / 2
            color: Kirigami.Theme.alternateBackgroundColor
        }
        onClicked: root.downloadRequested()
    }

    QQC2.ProgressBar {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.margins: Kirigami.Units.smallSpacing
        from: 0
        to: 100
        value: root.mediaProgress
        visible: root.busy
        Accessible.name: i18nc("@info:accessibility", "Download progress: %1 percent", root.mediaProgress)
    }

    RowLayout {
        id: voiceRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        spacing: Kirigami.Units.smallSpacing
        visible: root.cached

        QQC2.ToolButton {
            icon.name: root.playing ? "media-playback-pause" : "media-playback-start"
            text: root.playing ? i18nc("@action:button", "Pause") : i18nc("@action:button", "Play")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: text
            enabled: playerLoader.item !== null
            onClicked: {
                const player = playerLoader.item;
                if (player === null)
                    return;
                if (player.playbackState === Multimedia.MediaPlayer.PlayingState)
                    player.pause();
                else
                    player.play();
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            QQC2.Slider {
                Layout.fillWidth: true
                from: 0
                to: playerLoader.item !== null ? playerLoader.item.duration : 0
                value: playerLoader.item !== null ? playerLoader.item.position : 0
                enabled: playerLoader.item !== null
                Accessible.name: i18nc("@info:accessibility", "Seek")
                onMoved: {
                    if (playerLoader.item !== null)
                        playerLoader.item.position = value;
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.disabledTextColor
                text: {
                    if (playerLoader.item !== null && playerLoader.item.duration > 0)
                        return root.prettyDuration(playerLoader.item.position / 1000) + " / " + root.prettyDuration(playerLoader.item.duration / 1000);
                    return root.prettyDuration(root.mediaDuration);
                }
            }
        }

        Kirigami.Icon {
            Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
            Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
            source: "audio-input-microphone"
            visible: root.mediaDuration === 0 || root.mediaUrl !== ""
        }
    }
}
