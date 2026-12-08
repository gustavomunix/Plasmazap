import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// F2b.4 regression test: avatars painted past their box (the icon-only
// rail footer avatar filled its whole ToolButton; the chat header avatar
// overshot with a negative top margin; bare Elements.Avatar had no
// bounded implicit size). The element must stay within its own box.
import "../src/qml/elements" as Elements

TestCase {
    name: "Avatar"

    Component {
        id: avatarComponent
        Elements.Avatar {
            displayName: "Ada Lovelace"
        }
    }

    // No explicit size: the avatar owns a bounded gridUnit box, never an
    // unbounded fill, and clips to it.
    function test_implicit_size_bounded() {
        const a = avatarComponent.createObject(null, {});
        verify(a !== null, "Avatar failed to instantiate");
        compare(a.implicitWidth, Kirigami.Units.gridUnit * 2.5);
        compare(a.implicitHeight, Kirigami.Units.gridUnit * 2.5);
        verify(a.clip, "Avatar must clip to its box");
        a.destroy();
    }

    // Explicit sizes win over the implicit box.
    function test_explicit_size_respected() {
        const a = avatarComponent.createObject(null, {
            width: 32,
            height: 32
        });
        verify(a !== null, "Avatar failed to instantiate");
        compare(a.width, 32);
        compare(a.height, 32);
        a.destroy();
    }
}
