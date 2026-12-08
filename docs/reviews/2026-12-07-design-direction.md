# Design direction (user decision, revised 2026-12-08)

**Layout and structure = WhatsApp macOS app. Rendering = Plasma: Kirigami + Breeze.**
We reproduce the WhatsApp desktop presentation (columns, proportions, components, flows) but draw it
with Kirigami/QQC2 components, `Kirigami.Theme` colour roles, `Kirigami.Units` sizes and Breeze icons.
No WhatsApp proprietary assets (icons, doodle wallpaper, brand green) are copied.

Supersedes the 2026-12-07 rule "look = Kaidan". Kaidan and NeoChat remain implementation references
for how to build these pieces natively in Kirigami (models, delegates, bubbles, rail).

## Screens (from the macOS app, see labs/recon/analysis/B-*.md and C-macos-ui-spec.md)
- Sidebar: Chats (badge), Updates, Calls, Media, Meta AI omitted; collapsible "More": Locked,
  Archived, Starred; profile footer ("You" + edit).
- Chat list column: ⋯ menu, "Chats" title, + new-chat button; rounded search field; filter chips
  All/Unread/Favorites/Groups; rows with avatar, name, time, preview with ticks, unread badge;
  "end-to-end encrypted" footer.
- Conversation: header avatar + name + video/call/⋯; date chips; encryption and system notices;
  bubbles with tail, time + ticks inside; patterned background drawn from theme colours.
- Composer: + opens a popup grid (File, Photos and videos, Poll, Event, Contact), rounded field,
  emoji, mic that becomes send.

Measurements and the component/icon mapping come from labs/recon/analysis/C-macos-ui-spec.md.
