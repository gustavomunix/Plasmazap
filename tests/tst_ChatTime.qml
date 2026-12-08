import QtTest

// Unit test for the chat-row date buckets (Task 16, item 4).
// ChatTime.js is QML-free pure JS (Date arithmetic only): today -> time,
// yesterday -> "Ontem", weekday short name within 7 days, short date after.
import "../src/qml/chats/ChatTime.js" as ChatTime

TestCase {
    name: "ChatTime"

    // Fixed "now": 2026-12-08 15:00 local. All expectations are relative to
    // local midnights so they hold in any timezone.
    readonly property real noon: {
        const n = new Date(2026, 11, 8, 15, 0, 0);
        return n.getTime();
    }

    function secs(d) {
        return Math.floor(d.getTime() / 1000);
    }

    function test_invalid() {
        compare(ChatTime.dateKind(0, noon), 0);
        compare(ChatTime.dateKind(-5, noon), 0);
    }

    function test_today() {
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 8, 9, 30)), noon), 1);
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 8, 0, 5)), noon), 1);
    }

    function test_future_is_today() {
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 8, 23, 59)), noon), 1);
    }

    function test_yesterday() {
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 7, 22, 10)), noon), 2);
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 7, 0, 1)), noon), 2);
    }

    function test_weekday() {
        // 2..6 days ago -> short weekday name bucket.
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 6, 12, 0)), noon), 3);
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 2, 12, 0)), noon), 3);
    }

    function test_two_days_ago() {
        // Exact w4 screenshot case: Dec 6 (Sunday) with "now" Dec 8 must be
        // the short-weekday bucket, never a long date string.
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 6, 12, 0)), noon), 3);
    }

    function test_old_date() {
        // 7+ days ago -> short locale date bucket.
        compare(ChatTime.dateKind(secs(new Date(2026, 11, 1, 12, 0)), noon), 4);
        compare(ChatTime.dateKind(secs(new Date(2025, 5, 15, 12, 0)), noon), 4);
    }
}
