import QtTest
import QtQuick

// W15/T51: full media viewer — gallery prev/next + counter,
// save-to-Downloads request, video controls, wheel/pinch zoom
// 1..4, view-once consumed (not persisted) on close.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_MediaViewer.qml
import "../src/qml/chat" as Chat

TestCase {
    name: "MediaViewerTest"

    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) if (out.indexOf(data[i]) === -1) out.push(data[i]);
        if (item.contentItem && out.indexOf(item.contentItem) === -1) out.push(item.contentItem);
        if (item.header && out.indexOf(item.header) === -1) out.push(item.header);
        if (item.footer && out.indexOf(item.footer) === -1) out.push(item.footer);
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

    Component {
        id: viewerComponent
        Window {
            property alias viewer: inner
            width: 800
            height: 600
            visible: true
            Chat.MediaViewer {
                id: inner
                anchors.fill: parent
                property int saveCount: 0
                property string savedUrl: ""
                property int voClosedCount: 0
                property string voClosedId: ""
                onSaveRequested: (url) => {
                    saveCount++;
                    savedUrl = url;
                }
                onViewOnceClosed: (msgId) => {
                    voClosedCount++;
                    voClosedId = msgId;
                }
            }
        }
    }

    function makeViewer() {
        const win = viewerComponent.createObject(null);
        verify(win !== null, "MediaViewer window failed");
        wait(60);
        return win.viewer;
    }

    function galleryItems() {
        return [
            { msgId: "a", kind: "image", url: "file:///tmp/a.jpg", caption: "first", senderName: "Ana", tsMs: 1700000000000 },
            { msgId: "b", kind: "image", url: "file:///tmp/b.jpg", caption: "second", senderName: "Bob", tsMs: 1700000100000 },
            { msgId: "c", kind: "video", url: "file:///tmp/c.mp4", caption: "third", senderName: "Ana", tsMs: 1700000200000 }
        ];
    }

    // Gallery steps with counter; ends clamp (no wrap).
    function test_gallery_step_and_counter() {
        const v = makeViewer();
        verify(typeof v.openGallery === "function", "viewer must expose openGallery (T51)");
        v.openGallery(galleryItems(), 0);
        wait(40);
        verify(v.visible === true, "viewer must show");
        verify(v.currentIndex === 0, "starts at first item");
        const counter = findByName(v, "mediaCounter");
        verify(counter !== null && counter.text === "1 / 3",
               "counter must read '1 / 3', got: " + (counter ? counter.text : "null"));
        v.nextItem();
        verify(v.currentIndex === 1, "next must advance");
        v.nextItem();
        v.nextItem();
        verify(v.currentIndex === 2, "next must clamp at the last item");
        v.prevItem();
        verify(v.currentIndex === 1, "prev must go back");
        v.closeViewer();
        verify(v.visible === false, "closeViewer must hide");
        v.destroy();
    }

    // Zoom clamps to 1..4.
    function test_zoom_clamps() {
        const v = makeViewer();
        v.openGallery(galleryItems(), 0);
        wait(40);
        v.setZoom(2.5);
        verify(v.zoomScale === 2.5, "zoom must apply, got: " + v.zoomScale);
        v.setZoom(10);
        verify(v.zoomScale === 4, "zoom must clamp at 4, got: " + v.zoomScale);
        v.setZoom(0.2);
        verify(v.zoomScale === 1, "zoom must clamp at 1, got: " + v.zoomScale);
        v.closeViewer();
        v.destroy();
    }

    // Save button requests the current file exactly once.
    function test_save_requests_current_url() {
        const v = makeViewer();
        v.openGallery(galleryItems(), 1);
        wait(40);
        const save = findByName(v, "saveMediaButton");
        verify(save !== null, "save button must exist");
        save.clicked(null);
        wait(30);
        verify(v.saveCount === 1, "save must emit once");
        verify(v.savedUrl === "file:///tmp/b.jpg", "save must target current item, got: " + v.savedUrl);
        v.closeViewer();
        v.destroy();
    }

    // Video items expose play/pause + seek + mute controls.
    function test_video_controls_present() {
        const v = makeViewer();
        v.openGallery(galleryItems(), 2);
        wait(60);
        verify(v.isVideo === true, "third item must be video");
        const controls = findByName(v, "videoControls");
        verify(controls !== null && controls.visible === true, "video controls must show for video");
        verify(findByName(v, "playPauseButton") !== null, "play/pause button must exist");
        verify(findByName(v, "seekSlider") !== null, "seek slider must exist");
        verify(findByName(v, "muteButton") !== null, "mute button must exist");
        v.closeViewer();
        v.destroy();
    }

    // View-once: close emits consumption exactly once, no gallery.
    function test_view_once_consumed_on_close() {
        const v = makeViewer();
        v.openSingle("file:///tmp/secret.jpg", "image", "secret", "vo1");
        wait(40);
        verify(v.currentItem === null, "view-once must not enter the gallery");
        v.closeViewer();
        wait(30);
        verify(v.voClosedCount === 1 && v.voClosedId === "vo1",
               "close must consume view-once once, got: " + v.voClosedCount + "/" + v.voClosedId);
        v.closeViewer();
        verify(v.voClosedCount === 1, "second close must not re-consume");
        v.destroy();
    }
}
