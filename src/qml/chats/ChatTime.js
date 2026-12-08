// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Pure day-bucket for the chat-row date column (QML-free: Date arithmetic
// only, no Qt.* or i18n — the delegate owns the visible strings).
// 0 = none (ts <= 0), 1 = today, 2 = yesterday, 3 = weekday (< 7 days),
// 4 = short locale date (7+ days). Future timestamps read as today.
.pragma library

function dateKind(tsSec, nowMs) {
    if (!(tsSec > 0))
        return 0;
    const now = new Date(nowMs);
    const midnight = new Date(now);
    midnight.setHours(0, 0, 0, 0);
    const day = new Date(tsSec * 1000);
    const dayMidnight = new Date(day);
    dayMidnight.setHours(0, 0, 0, 0);
    const diff = Math.round((midnight.getTime() - dayMidnight.getTime()) / 86400000);
    if (diff <= 0)
        return 1;
    if (diff === 1)
        return 2;
    if (diff < 7)
        return 3;
    return 4;
}
