// SPDX-License-Identifier: GPL-3.0-or-later
// T57 correction: the single ringtone owner. Instantiated once by the
// shell next to the CallCard; plays the freedesktop sound-theme call
// tone (QtMultimedia, looped) while the call rings (incoming or
// outgoing) and stops on accept/end (phase active / call cleared).
// Honest silent fallback: when the theme file is missing or the
// backend errors, playback simply stops — no fake tone, no warning
// spam. `shouldRing` mirrors `ringtone_should_play` in calls_model.rs.
import QtQuick
import QtMultimedia as Multimedia

Item {
    id: ring
    objectName: "ringtonePlayer"
    visible: false

    property string callId: ""
    property string phase: ""
    readonly property bool shouldRing: ring.callId !== "" && (ring.phase === "incoming" || ring.phase === "outgoing" || ring.phase === "ringing")
    readonly property bool soundFailed: player.error !== Multimedia.MediaPlayer.NoError
    readonly property bool soundPlaying: player.playbackState === Multimedia.MediaPlayer.PlayingState

    function syncPlayback() {
        if (ring.shouldRing)
            player.play();
        else
            player.stop();
    }

    onShouldRingChanged: ring.syncPlayback()
    onPhaseChanged: ring.syncPlayback()

    Multimedia.MediaPlayer {
        id: player
        loops: Multimedia.MediaPlayer.Infinite
        audioOutput: Multimedia.AudioOutput {
        }
        source: ring.phase === "outgoing" ? "file:///usr/share/sounds/freedesktop/stereo/phone-outgoing-call.oga" : "file:///usr/share/sounds/freedesktop/stereo/phone-incoming-call.oga"
        onErrorChanged: {
            if (error !== Multimedia.MediaPlayer.NoError)
                stop();
        }
    }
}
