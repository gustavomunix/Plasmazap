# Design direction (user decision, 2026-12-07)

**Look and feel = Kaidan, near 1:1** (it looks native to Plasma). WhatsApp (macOS app, web clones) is only a
*feature inventory*: which sections, actions and menus exist. Never copy WhatsApp styling (green accent, dark
chrome, pill chips, big round "+" button). When the two conflict, Kaidan wins.

## Kaidan-styled, with WhatsApp's feature set
- **Left rail**: NeoChat-style icon rail (the only non-Kaidan zone, already in NavRail.qml). WhatsApp's sections:
  Chats (unread badge), Updates, Communities, Calls, Media; plus Locked, Archived, Starred; own avatar at the
  bottom opens the profile/settings.
- **Chat list**: Kaidan RosterPage as is (compact search field, filter via Kaidan's toolbar/filter button,
  roster item with avatar, name, time, preview with "Draft:"/"Me:", counter). WhatsApp's filters
  All/Unread/Favorites/Groups go in Kaidan's filter UI, not as chips.
- **Conversation**: Kaidan ChatPage as is (MessageBackground bubbles, ChatInfo date pills, tiled background,
  "New" divider, reactions). WhatsApp's extras as Kaidan-styled elements: E2E-encryption info notice, header
  call/video/search buttons, read ticks.
- **Composer**: Kaidan's MessageComposition. The attach button offers WhatsApp's items (File, Photos and
  videos, Poll, Event, Contact) in a Kirigami menu/popup in Kaidan style; mic button when the field is empty.

Kirigami.Theme colours only, Breeze icon names only, i18n everywhere.
