// SPDX-License-Identifier: GPL-3.0-or-later
// Voice-note / audio bubble (T47): Canvas waveform (64-point bars
// from the bridge `waveform` role, deterministic fallback bars when
// the wire carried none), tap-to-seek on the wave, play/pause via
// playToggle() with single-player coordination signals, a 1x/1.5x/2x
// rate chip persisted through the bridge, and a one-shot played
// emission. Remote rows show download/retry affordances.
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
    // Bridge media id (single-player coordinator key).
    property string mediaId: ""
    // Waveform bars 0..255 (`waveform` role JSON array or var list).
    property var waveform: []
    // Transfer state ("failed"/"expired" -> retry affordance).
    property string mediaState: ""

    signal downloadRequested()
    // Coordinator: this bubble wants playback (ChatPage pauses prev).
    signal playRequested(string mediaId)
    // First play of this bubble: emit the played receipt once.
    signal playedRequested()
    // Rate chip changed (persisted bridge-side).
    signal rateRequested(int percent)

    readonly property bool cached: root.mediaUrl !== ""
    readonly property bool busy: !root.cached && root.mediaProgress >= 0
    readonly property bool failed: root.mediaState === "failed" || root.mediaState === "expired"
    readonly property bool playing: !root.forcePaused && playerLoader.item !== null && playerLoader.item.playing

    // Coordinator force-pause (another bubble started playing).
    property bool forcePaused: false
    // One-shot played emission guard.
    property bool _playedEmitted: false
    // Last seek fraction from the wave (0..1), test/probe surface.
    property real seekFraction: 0
    // Current playback rate percent (chip cycles 100/150/200).
    property int audioRate: 100
    readonly property var _rates: [100, 150, 200]

    function prettyDuration(totalSecs) {
        const total = Math.max(0, Math.floor(totalSecs));
        const m = Math.floor(total / 60);
        const s = total % 60;
        return m + ":" + (s < 10 ? "0" + s : s);
    }

    // Bars as numbers 0..255: bridge waveform, else a deterministic
    // fallback pattern derived from the duration (stable per row).
    function bars() {
        let raw = root.waveform;
        if (typeof raw === "string" && raw !== "") {
            try { raw = JSON.parse(raw); } catch (e) { raw = []; }
        }
        const out = [];
        if (raw && raw.length > 0) {
            for (let i = 0; i < raw.length; i++)
                out.push(Math.max(0, Math.min(255, Number(raw[i]) || 0)));
            return out;
        }
        const n = 48;
        const seed = 1 + (root.mediaDuration % 97);
        for (let i = 0; i < n; i++)
            out.push(40 + Math.floor(180 * Math.abs(Math.sin(i * 0.7 + seed))));
        return out;
    }

    function positionFraction() {
        if (playerLoader.item !== null && playerLoader.item.duration > 0)
            return Math.min(1, Math.max(0, playerLoader.item.position / playerLoader.item.duration));
        return root.seekFraction;
    }

    function seekAt(fraction) {
        root.seekFraction = Math.min(1, Math.max(0, fraction));
        if (playerLoader.item !== null && playerLoader.item.duration > 0)
            playerLoader.item.position = root.seekFraction * playerLoader.item.duration;
        waveCanvas.requestPaint();
    }

    function playToggle() {
        const player = playerLoader.item;
        if (player === null)
            return;
        if (root.playing) {
            player.pause();
        } else {
            root.forcePaused = false;
            root.playRequested(root.mediaId);
            if (!root._playedEmitted) {
                root._playedEmitted = true;
                root.playedRequested();
            }
            player.playbackRate = root.audioRate / 100;
            player.play();
        }
    }

    // Single-player coordinator: ChatPage calls this on the bubble
    // that was playing when another bubble starts.
    function pausePlayback() {
        root.forcePaused = true;
        if (playerLoader.item !== null)
            playerLoader.item.pause();
    }

    function cycleRate() {
        let idx = root._rates.indexOf(root.audioRate);
        idx = (idx + 1) % root._rates.length;
        root.audioRate = root._rates[idx];
        if (playerLoader.item !== null)
            playerLoader.item.playbackRate = root.audioRate / 100;
        root.rateRequested(root.audioRate);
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
                waveCanvas.requestPaint();
            }
            onPositionChanged: waveCanvas.requestPaint()
        }
    }

    // Download / retry affordance for remote rows.
    QQC2.ToolButton {
        objectName: root.failed ? "mediaRetryButton" : "mediaDownloadButton"
        anchors.centerIn: parent
        icon.name: root.failed ? "view-refresh" : "download"
        text: root.failed ? i18nc("@action:button", "Retry download") : i18nc("@action:button", "Download voice message")
        display: QQC2.AbstractButton.IconOnly
        Accessible.name: text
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
            onClicked: root.playToggle()
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            Canvas {
                id: waveCanvas
                objectName: "waveCanvas"
                Layout.fillWidth: true
                implicitHeight: Kirigami.Units.gridUnit * 1.8
                Accessible.name: i18nc("@info:accessibility", "Voice message waveform. Activate to seek.")

                onPaint: {
                    const ctx = getContext("2d");
                    ctx.reset();
                    const data = root.bars();
                    if (data.length === 0)
                        return;
                    const played = root.positionFraction();
                    const barW = Math.max(2, width / data.length);
                    const mid = height / 2;
                    for (let i = 0; i < data.length; i++) {
                        const h = Math.max(2, (data[i] / 255) * (height - 2));
                        const done = (i + 0.5) / data.length <= played;
                        ctx.fillStyle = done ? Kirigami.Theme.highlightColor : Kirigami.Theme.disabledTextColor;
                        const x = i * barW;
                        ctx.fillRect(x, mid - h / 2, Math.max(1, barW - 1), h);
                    }
                }
                Component.onCompleted: requestPaint()

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: (mouse) => root.seekAt(mouse.x / Math.max(1, width))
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

        QQC2.ToolButton {
            objectName: "rateChip"
            text: root.audioRate === 150 ? "1.5×" : (root.audioRate === 200 ? "2×" : "1×")
            Accessible.name: i18nc("@info:accessibility", "Playback speed %1", text)
            onClicked: root.cycleRate()
        }

        Kirigami.Icon {
            Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
            Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
            source: "audio-input-microphone"
        }
    }
}
