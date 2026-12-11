import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// W13/T47: waveform audio (seek on wave, rate chip, single-player
// coordination, played emission), inline video play/pause + error,
// GIF toggle, document caption/save-as/reveal, media retry state.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_MediaContent.qml
import "../src/qml/chat/media" as Media

TestCase {
    name: "MediaContent"

    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) if (out.indexOf(data[i]) === -1) out.push(data[i]);
        if (item.contentItem && out.indexOf(item.contentItem) === -1) out.push(item.contentItem);
        const acts = item.actions || [];
        for (let i = 0; i < acts.length; i++) if (out.indexOf(acts[i]) === -1) out.push(acts[i]);
        return out;
    }
    function findDeep(item, pred) {
        if (!item) return null;
        if (pred(item)) return item;
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) {
            const f = findDeep(kids[i], pred);
            if (f) return f;
        }
        return null;
    }
    function findByName(item, name) {
        return findDeep(item, function(it) { return it.objectName === name; });
    }
    function findByIcon(item, iconName) {
        return findDeep(item, function(it) {
            return it.icon && it.icon.name === iconName;
        });
    }

    Component {
        id: audioComponent
        Media.AudioContent { width: 300 }
    }

    function makeAudio(extra) {
        const a = audioComponent.createObject(null, Object.assign({
            mediaUrl: "file:///tmp/voice.ogg", mediaProgress: -1, mediaDuration: 14,
            mediaId: "mid1", waveform: [10, 60, 30, 90, 45, 70, 20, 80]
        }, extra || {}));
        verify(a !== null, "AudioContent failed to instantiate");
        wait(50);
        return a;
    }

    // Seek at 50% of the wave records the fraction and (with a real
    // player) would set position; rate chip cycles 1x/1.5x/2x.
    function test_audio_waveform_seek_and_rate() {
        const a = makeAudio();
        verify(typeof a.seekAt === "function", "AudioContent must expose seekAt(fraction) (T47)");
        a.seekAt(0.5);
        compare(a.seekFraction, 0.5);
        const chip = findByName(a, "rateChip");
        verify(chip !== null, "rate chip must exist");
        let rate = null;
        a.rateRequested.connect(function(r) { rate = r; });
        compare(a.audioRate, 100);
        chip.clicked();
        compare(a.audioRate, 150);
        compare(rate, 150);
        chip.clicked();
        compare(a.audioRate, 200);
        chip.clicked();
        compare(a.audioRate, 100);
        a.destroy();
    }

    // Play emits coordination + played exactly once; pausePlayback
    // (single-player coordinator) force-pauses a bubble.
    function test_audio_play_coordination_and_played() {
        const a = makeAudio();
        let plays = 0;
        let heard = 0;
        a.playRequested.connect(function(id) { plays++; compare(id, "mid1"); });
        a.playedRequested.connect(function() { heard++; });
        a.playToggle();
        compare(plays, 1);
        compare(heard, 1);
        a.playToggle();
        a.playToggle();
        compare(heard, 1, "played must fire once per bubble");
        a.pausePlayback();
        verify(a.forcePaused === true, "coordinator pause must stick");
        a.destroy();
    }

    Component {
        id: videoComponent
        Media.VideoContent { width: 300 }
    }

    // Inline video: play toggles inline playback state, pause stops
    // it; the viewer-open affordance stays separate.
    function test_video_inline_toggle() {
        const v = videoComponent.createObject(null, {
            mediaUrl: "file:///tmp/clip.mp4", thumbnail: "", mediaProgress: -1,
            mediaDuration: 12, caption: ""
        });
        verify(v !== null, "VideoContent failed");
        wait(50);
        verify(typeof v.toggleInline === "function", "VideoContent must expose toggleInline() (T47)");
        let opened = 0;
        v.openRequested.connect(function() { opened++; });
        v.toggleInline();
        verify(v.inlinePlaying === true, "inline playback must start");
        compare(opened, 0);
        v.toggleInline();
        verify(v.inlinePlaying === false, "second toggle must pause inline playback");
        v.destroy();
    }

    Component {
        id: imageComponent
        Media.ImageContent { width: 300 }
    }

    // GIF: animated image toggles play/pause, starts paused.
    function test_gif_toggle() {
        const img = imageComponent.createObject(null, {
            mediaUrl: "file:///tmp/anim.gif", thumbnail: "", mediaProgress: -1,
            caption: "", animated: true
        });
        verify(img !== null, "ImageContent failed");
        wait(50);
        const anim = findDeep(img, function(it) { return it.frameCount !== undefined; });
        verify(anim !== null, "animated sources must use AnimatedImage (T47)");
        verify(anim.playing === false, "GIF must start paused (no eternal autoplay)");
        verify(typeof img.toggleGif === "function", "ImageContent must expose toggleGif()");
        img.toggleGif();
        verify(anim.playing === true, "tap must play the GIF");
        img.toggleGif();
        verify(anim.playing === false, "second tap must pause the GIF");
        img.destroy();
    }

    // Failed/expired media surfaces a retry affordance, not download.
    function test_media_retry_state() {
        const img = imageComponent.createObject(null, {
            mediaUrl: "", thumbnail: "", mediaProgress: -1, caption: "", mediaState: "failed"
        });
        verify(img !== null, "ImageContent failed");
        wait(30);
        const retry = findByName(img, "mediaRetryButton");
        verify(retry !== null && retry.visible === true, "failed media must show retry (T47)");
        let fetched = 0;
        img.downloadRequested.connect(function() { fetched++; });
        retry.clicked();
        compare(fetched, 1);
        img.destroy();
    }

    Component {
        id: fileComponent
        Media.FileContent { width: 300 }
    }

    // Document: separate caption line, save-as + reveal when cached.
    function test_file_caption_and_actions() {
        const f = fileComponent.createObject(null, {
            fileName: "report.pdf", mediaSize: 2048, mediaProgress: -1,
            cached: true, caption: "Quarterly report"
        });
        verify(f !== null, "FileContent failed");
        wait(30);
        const cap = findByName(f, "fileCaption");
        verify(cap !== null && cap.visible === true, "separate caption line must show (T47)");
        verify(findByName(f, "fileSaveAs") !== null, "save-as action must exist when cached");
        verify(findByName(f, "fileReveal") !== null, "reveal action must exist when cached");
        f.destroy();
    }
}
