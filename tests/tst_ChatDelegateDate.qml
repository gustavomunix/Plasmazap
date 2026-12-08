import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// Renderer-level regression test for the w4 long-date bug (Task 18,
// item 2): `ChatDelegate.chatTime()` must map bucket 3 (within 7 days) to
// the SHORT weekday via the 2-arg `Qt.formatDate(day, "ddd")` form. The
// 3-arg `(day, Qt.locale(), "ddd")` overload does not exist and silently
// falls back to the long date ("domingo, 6 de dezembro de 2026"), while the
// bucket unit test (`tst_ChatTime.qml`) still passes — so only this test
// guards the renderer. Bucket 1/4 paths are covered too; bucket 2 needs
// the app i18n context, so it stays bucket-tested only.
import "../src/qml/chats" as Chats

TestCase {
    name: "ChatDelegateDate"

    Component {
        id: delegateComponent
        Chats.ChatDelegate {
            jid: "a@s.whatsapp.net"
            name: ""
            kind: "dm"
            unreadCount: 0
            isMuted: false
            isLocked: false
            pinned: false
            archived: false
            favorite: false
            searchVisible: true
            searchText: ""
            model: ({
                displayName: "",
                lastMessage: "Hi",
                lastMessageIsOwn: false,
                lastMessageSenderName: "",
                isFallbackName: true,
                avatarUrl: ""
            })
            index: 0
        }
    }

    function makeDelegate(ts) {
        const d = delegateComponent.createObject(null, {
            lastTs: ts
        });
        verify(d !== null, "ChatDelegate failed to instantiate");
        return d;
    }

    function noonDaysAgo(n) {
        const d = new Date();
        d.setDate(d.getDate() - n);
        d.setHours(12, 0, 0, 0);
        return d;
    }

    // Two days ago must render the short weekday, never a long date.
    function test_two_days_ago_renders_short_weekday() {
        const day = noonDaysAgo(2);
        const ts = Math.floor(day.getTime() / 1000);
        const delegate = makeDelegate(ts);
        const got = delegate.chatTime(ts);
        const want = Qt.formatDate(day, "ddd");
        compare(got, want);
        verify(got.indexOf(",") === -1, "rendered date must be short, got: " + got);
        delegate.destroy();
    }

    // An old date renders the short locale date.
    function test_old_date_renders_short_date() {
        const day = new Date(2025, 5, 15, 12, 0, 0);
        const ts = Math.floor(day.getTime() / 1000);
        const delegate = makeDelegate(ts);
        compare(delegate.chatTime(ts), Qt.formatDate(day, Qt.LocaleShortDate));
        delegate.destroy();
    }

    // Today renders the short locale time.
    function test_today_renders_short_time() {
        const day = new Date();
        const ts = Math.floor(day.getTime() / 1000);
        const delegate = makeDelegate(ts);
        compare(delegate.chatTime(ts), Qt.formatTime(day, Qt.LocaleShortFormat));
        delegate.destroy();
    }
}
