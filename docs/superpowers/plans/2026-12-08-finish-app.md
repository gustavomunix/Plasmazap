# Finish the app — wave plan (2026-12-08)

Spec: docs/superpowers/specs/2026-12-06-whatsapp-plasma-design.md §8; design direction docs/reviews/2026-12-07-design-direction.md (updated: Kaidan look, NeoChat rail, WhatsApp features). Recon: .superpowers/sdd/2026-12-08-finish-app/recon/{ui,phases}.md (IDs U*, P*).

## Wave 1 — what the user sees (UI shell + P1 leftovers)

Lots (disjoint files): L1 list column = Tasks 1-2; L2 conversation = Tasks 3-4; L3 avatars backend = Task 5; L4 shell/system = Task 6.

### Task 1: One-line chat preview and list row fixes (U1, U6c, U6d, P1-4)
- Files: src/store/names.rs (preview helper), src/bridge/chat_list_model.rs (role value only), src/qml/chats/ChatDelegate.qml.
- Requirement (user, verbatim): "tem um minimo de caracteres visivel na preview da mensagem... Esse é o comportamento certo que nao ta funcionando" — preview is ONE line, newlines collapsed, elided at the right edge using all available width; constant row height; date column fixed narrow; no emoji glyphs for state (use Breeze icons); locked-row cover per recon P1-4.
- Interfaces: `pub fn one_line_preview(body: &str) -> String` in names.rs (collapse whitespace/newlines, trim); lastMessage role returns it.
- Failing tests first: `one_line_preview_collapses_newlines`, `one_line_preview_trims`; QML probe with a 15-line body proves single-line rows.
- Run: gate commands. Commit: "fix: one-line chat previews".

### Task 2: Kaidan list column (U4a, U6b, P1-5 footer)
- Files: src/qml/chats/ChatListPage.qml, src/qml/chats/ChatDelegate.qml, src/qml/chats/ChatContextMenu.qml, src/qml/chat/EmptyChatPage.qml (empty-chat pill only).
- Requirement (user): "o shell do Kaidan é bem mais atraente e polido" — port Kaidan RosterPage header (compact search field + filter + favourite buttons in the header row, no big "Chats" title; WhatsApp filters All/Unread/Favorites/Groups exposed through Kaidan's filter UI), roster row layout and spacing from Kaidan RosterItemDelegate, EmptyChatPage like Kaidan (patterned background + centred pill). Avatar size per recon U4a. Keep new-chat (+) and ⋯ actions in Kaidan style.
- Interfaces: keep existing signals chatOpened(jid,name), unlockRequested, contextRequested.
- Tests: smoke --smoke-page=chats/ChatListPage and chat/EmptyChatPage, probe rows.
- Commit: "ui: Kaidan list column".

### Task 3: Open conversations at the newest message (U3)
- Files: src/qml/chat/ChatPage.qml (timeline only), src/bridge/message_model.rs if load order needs it.
- Requirement (user, verbatim): "a conversa abre no começo e nao na mensagem mais recente" — open positioned at the newest message; loading older on scroll-up keeps position (Kaidan ListView BottomToTop pattern).
- Tests: message_model unit test for ordering/load_older; probe ListView with 200 rows proves initial position at end.
- Commit: "fix: open chats at the newest message".

### Task 4: Kaidan conversation (U4b)
- Files: src/qml/chat/ChatPage.qml (header/bubbles wiring), src/qml/chat/MessageDelegate.qml, src/qml/elements/MessageBackground.qml (port Kaidan tail), src/qml/chat/Composer.qml, src/qml/chat/ReferencedMessage.qml.
- Requirement: port Kaidan ChatPage header, MessageBackground bubbles with real tail, ChatInfo date pills, ChatPageSendingPane look for our composer (keep WhatsApp attach grid items, emoji, mic/send), reply strip shows sender name (P1-5). Theme roles only.
- Tests: smoke chat/ChatPage, probe with own/other/group/quoted rows.
- Commit: "ui: Kaidan conversation".

### Task 5: Profile pictures backend (U2 backend part)
- Files: src/store/avatars.rs (new), src/store/schema.rs/migrations.rs, src/store/mod.rs, src/backend/actor.rs + session.rs (fetch via crate profile-picture API), src/bridge/chat_list_model.rs + message_model.rs + app_controller.rs (roles/properties only).
- Requirement (user, verbatim): "nao temos imagem de perfil" — download contact/group/self profile pictures with the crate API (verify exact fn in pinned version), cache files under the account media dir keyed by jid+picture id, refresh on picture-change events, expose `avatarUrl` (file:// URL or empty) role on ChatListModel and MessageModel and `selfAvatarUrl` on AppController. Rate-limit fetches; no network on the UI thread.
- Tests: cache path/key unit tests, actor test with FakeLink returning picture bytes.
- Commit: "feat: profile picture cache and avatarUrl roles".

### Task 6: Shell and system leftovers (P1-1, P1-2, P1-3, U6a, rail)
- Files: src/qml/Main.qml, src/qml/ReadyPage.qml, src/qml/nav/NavRail.qml, src/qml/system/Notifier.qml, src/bridge/notifier.rs, src/desktop/tray.rs, placeholder pages under src/qml/{updates,communities,calls,media,settings}.
- Requirement: notifier instantiated and working (notification with reply), tray unread badge updates, every rail entry routes to a page (stub pages styled like Kaidan empty state), no empty gray toolbar strip, slim NeoChat-style icon rail with tooltips (labels only when wide), footer avatar opens Settings.
- Tests: unit tests in notifier/tray per recon; smoke each page.
- Commit per item.

### Task 7: Profile pictures in the UI (U2 QML part)
- Files: src/qml/chats/ChatDelegate.qml, src/qml/chat/ChatPage.qml (header avatar only), src/qml/chat/MessageDelegate.qml (group sender avatar), src/qml/nav/NavRail.qml (footer), src/qml/elements/Avatar.qml (new or adapt Kaidan's Avatar).
- Requirement: show the avatarUrl/selfAvatarUrl from Task 5 with Kirigami.Avatar (source = url, name = displayName for initials fallback, person/group icon fallback); round, Kaidan sizes.
- Tests: smoke touched pages; probe rows with and without avatarUrl.
- Commit: "ui: show profile pictures".

### Task 8: Real contact names, no raw LIDs (U5, live evidence)
- Files: src/store/names.rs, src/store/chats.rs, src/backend/history.rs, src/backend/translate.rs, src/debug_names.rs (avoid actor.rs/session.rs: another lot edits them; if unavoidable keep the change minimal and isolated).
- Evidence (real account, 2026-12-08 screenshot): many rows still titled by bare LID user parts (15-digit numbers such as 28153879732388) and phone rows show "+55 11 9xxxx-xxxx" with no contact name, although the WhatsApp phone shows names. Investigate with `--debug-names` counts and the crate sources ($HOME/.local/share/cargo/registry/.../whatsapp-rust*, labs/whatsapp-rust): where the crate exposes LID<->PN mappings (lid-pn mapping store/events, history-sync `phoneNumberToLidMappings`, `pushname` in history conversations, contact app-state `contact` actions with full/first name), persist them and resolve names through them. Never log names/numbers/contents.
- Tests: unit tests per new mapping source (history-sync mapping row → pn_for_lid; contact action → display name; LID chat with only mapping → phone/name instead of LID digits); `--debug-names` shows unresolved-LID count.
- Commit: "fix: resolve LID chats and contact names".

### Task 9: List polish from live screenshot (Kaidan density)
- Files: src/qml/chats/ChatDelegate.qml, src/qml/chats/ChatListPage.qml, src/store/names.rs (preview label only, coordinate with Task 8 by keeping to the preview function).
- Evidence (real account screenshot): rows far taller than Kaidan RosterItemDelegate (port its exact paddings/spacing, avatar size and no heavy separators); filter chips All/Unread/Favorites/Groups still shown as a chip row — move them into the filter button menu (Kaidan RosterFilteringArea style) with the active filter indicated; date column elided ("domingo, 6 …") — use short relative form (time today, "Ontem"/weekday this week via locale, short date otherwise) and size the label to its content; outgoing status icon renders as a queued-mail glyph — use Breeze tick-like icons verified in labs/breeze-icons (sent/delivered/read, read tinted with Theme.focusColor/linkColor), or Kaidan's message-state icons; "Unsupported message" appears for many previews — map common types (reactions, edits, revokes, protocol/system messages, stickers, albums, polls, view-once, calls) to proper i18n labels or skip non-displayable protocol messages when choosing the last message.
- Tests: preview label unit tests per type; smoke + probe rows.
- Commit per item.

## Wave 2 — names, media, chat actions

Lots: L9 media = Tasks 11-12; L10 chat actions = Task 13; L8 names = Task 10 (after Task 9 lands). Shared enums (Command/ModelDelta in src/backend/messages.rs, actor dispatch): add variants at the END of enums/match arms, in a single contiguous block, to keep merges textual.

### Task 10: Contact and push names via app-state sync (live evidence)
- Files: src/backend/history.rs, src/backend/translate.rs, src/store/names.rs (name chain only), src/store/chats.rs, src/backend/actor.rs (event intake only).
- Evidence: after Task 8 the real account shows phone numbers (+55 11 9xxxx-xxxx) for every DM and no contact names; WhatsApp on the phone shows names. Linked devices learn names from app-state sync (contact actions with fullName/firstName in the critical/regular collections), push names (PushName events, history-sync pushnames), and business verified names. Verify in the crate sources which of these the pinned whatsapp-rust exposes (events ContactUpdate / PushNameUpdate / BusinessName..., app-state resync APIs) and make sure app-state sync is actually requested at login (full resync if the store has no app-state version) and its contact/pushname results persisted and shown. Never log names, numbers or contents.
- Tests: event → store unit tests per source; name-chain priority test (contact full name > push name > verified business name > phone); `--debug-names` counts by source.
- Commit: "fix: contact names from app-state sync and push names".

### Task 11: Media transfer backend (P2-1)
- Files: src/backend/media.rs (new), src/backend/messages.rs (Command/ModelDelta block at end), src/backend/actor.rs (dispatch block), src/store/media.rs, src/bridge/message_model.rs (mediaUrl/thumbnail/progress roles only).
- Requirement: recon P2-1 — auto-download thumbnails and images/stickers (size cap), on-demand download for video/audio/documents, encrypted local cache, reupload on expiry, progress deltas; upload for sending images/videos/documents. Use only the crate APIs cited in recon (download/upload/reupload).
- Tests: cache round-trip, redownload-after-expiry with FakeLink, progress delta test.
- Commit per sub-feature.

### Task 12: Media in the timeline and composer (P2-4)
- Files: src/qml/chat/MessageDelegate.qml (media branch hook only), src/qml/chat/media/*.qml (new: ImageContent, VideoContent, AudioContent, FileContent, StickerContent ported from Kaidan elements), src/qml/chat/MediaViewer.qml (new), src/qml/chat/Composer.qml (attach popup: File, Photos and videos; DropArea; paste image).
- Requirement: recon P2-4 — Kaidan-style media bubbles with thumbnail, progress, tap to open viewer / external app, file chips with size, audio player; attach + drag&drop + paste send via Task 11 commands.
- Tests: smoke chat page with probe rows of each media type; zero warnings.
- Commit per component.

### Task 13: Chat actions both directions (P3-1)
- Files: src/backend/chat_actions.rs (new), src/backend/messages.rs (Command block at end), src/backend/actor.rs (dispatch/event block), src/store/chats.rs (writers), src/bridge/chat_list_model.rs (invokables), src/qml/chats/ChatContextMenu.qml.
- Requirement: recon P3-1 — archive/unarchive, pin/unpin, mute (8h/1w/always)/unmute, lock/unlock, mark read/unread, delete, clear via crate chat_actions; apply incoming app-state events (Pin/Mute/Archive/MarkChatAsRead/DeleteChat/ClearChat/LockChat) to the store and list; Archived/Locked sections and Unread/Favorites/Groups filters reflect it; pinned chats first with a pin icon.
- Tests: mock-link test per action; event→store idempotency tests; smoke.
- Commit per action group.

### Task 14: Shell polish from user screenshots (rail, list header, chat header, composer)
- Files: src/qml/nav/NavRail.qml, src/qml/ReadyPage.qml (rail placement only), src/qml/chats/ChatListPage.qml (header only), src/qml/chat/ChatPage.qml (header only), src/qml/chat/Composer.qml (look only), src/qml/elements/* as needed.
- User words (verbatim, pt-BR): "essa sidebar com os itens esta mal encaixada. Deve ser algo mais na pegada do NeoChat com os icones alinhados superiormente: Chats, Updates, Communities, Calls, Media, > More" ; "A barra com a imagem do perfil da pessoa esta sem paddings e respiros adequados." ; "O kaidan é dono das refs, basta ter curiosidade para ver".
- Screenshots (read them): /tmp/claude-1000/-home-gusmunix-Developer-WhatsApp-Plasma/5a677d5c-5e8a-4855-9fb3-ce922a21eec4/images/13.png (ours vs Kaidan list header), 14.png (WhatsApp rail), 15.png (our chat header: avatar touching edges, no padding, wrong icons), 16.png (Kaidan composer area), 17.png (Kaidan chat header: large avatar with breathing room, call/video/search icons).
- Rail: port NeoChat /home/gusmunix/Developer/WhatsApp-Plasma/labs/neochat/src/rooms/SpaceDrawer.qml structure — entries stacked from the TOP in this order: Chats, Updates, Communities, Calls, Media, then a "More" expander (arrow + label) revealing Locked, Archived, Starred; icon + label rows when wide, icon-only with tooltips when narrow; consistent item height/padding; profile avatar pinned at the bottom with proper margins. Nothing vertically centred or floating.
- List header: exactly Kaidan /home/gusmunix/Developer/WhatsApp-Plasma/labs/kaidan/src/qml/RosterPage.qml header — hamburger/menu button, rounded search field, small filter and favourite tool buttons (normal ToolButton icon size, not oversized), new-chat via menu or small button. No chip row: All/Unread/Favorites/Groups live in the filter button menu (Kaidan /home/gusmunix/Developer/WhatsApp-Plasma/labs/kaidan/src/qml/elements/RosterFilteringArea* or equivalent) with the active filter marked.
- Chat header: exactly Kaidan /home/gusmunix/Developer/WhatsApp-Plasma/labs/kaidan/src/qml/ChatPage.qml header (see 17.png): Kaidan avatar size and margins, name with Kirigami heading, right-side ToolButtons call-start, camera-video (verify Breeze names), search (system-search), overflow; vertical padding like Kaidan.
- Composer: Kaidan MessageComposition look (/home/gusmunix/Developer/WhatsApp-Plasma/labs/kaidan/src/qml/elements/ or ChatPage sending pane; 16.png): rounded field with emoji left, attach + mic/send right, proper margins.
- Tests: smoke ReadyPage, chats/ChatListPage, chat/ChatPage with probe rows, zero warnings. Commit per area.

### Task 15: Resizable list column and Esc closes the chat
- Files: src/qml/ReadyPage.qml, src/qml/chats/ChatListPage.qml (width hints only), src/qml/chat/ChatPage.qml (only if needed for close).
- User words (verbatim): "devem ser horizontalmente cambiavel o tamanho da conversa. a unica que nao mexe pra horizontal sao as [rail entries]. agora a gente consegue definir o tamanho do chat encurtando o tamanho das conversas e ESC fecha a conversa."
- Requirement: the chat-list column is resizable by dragging its right edge (Kirigami PageRow column resize: `Kirigami.ColumnView.interactiveResizeEnabled: true` with min/preferred/max widths, as Kaidan/NeoChat do — check /home/gusmunix/Developer/WhatsApp-Plasma/labs/neochat/src for interactiveResizeEnabled usage), the conversation takes the remaining width; the rail keeps a fixed width. Persist the chosen list width across restarts (KConfig/Settings already used in the app, or QtCore Settings). Esc closes the open conversation in ALL widths (wide: back to the empty-chat pane; narrow: back to the list); Esc must not fire while a popup/menu/search field consumes it.
- Tests: smoke ReadyPage; a QML probe asserting Esc pops the chat page in wide mode. Commit: "ui: resizable chat list and Esc closes chat".

### Task 16: Finish the shell polish Task 14 left undone (live screenshot)
- Files: src/qml/nav/NavRail.qml, src/qml/ReadyPage.qml (labelled threshold only), src/qml/chats/ChatListPage.qml (header), src/qml/chats/ChatDelegate.qml (date label only).
- Evidence: /home/gusmunix/Developer/WhatsApp-Plasma/labs/recon/screens/plasmazap-2026-12-08-w3.png (live app at ~1000 px wide, after Task 14) and the user's images 13-17 in /tmp/claude-1000/-home-gusmunix-Developer-WhatsApp-Plasma/5a677d5c-5e8a-4855-9fb3-ce922a21eec4/images/.
- Defects still visible, all must be fixed:
  1. Rail shows icons only at a normal window width and no "More" row. The user asked for a NeoChat-like sidebar listing, top-aligned: Chats, Updates, Communities, Calls, Media, "> More" (expander revealing Locked, Archived, Starred). Show icon+label rows whenever the window is >= gridUnit*45 (icon-only below that, with tooltips and the More expander still present as an icon). Label rows: left-aligned icon (iconSizes.smallMedium) + label, uniform row height, the Chats unread count right-aligned.
  2. Profile avatar in the rail footer touches the edges: give it Kirigami.Units.largeSpacing margins, iconSizes.medium-ish size, and in labelled mode show the account name next to it (like NeoChat's account footer, /home/gusmunix/Developer/WhatsApp-Plasma/labs/neochat/src/app/qml/AccountMenu.qml / rooms/UserInfo.qml).
  3. List header still not Kaidan: menu button must be Kaidan's hamburger (application-menu), search field rounded like Kaidan (image 13 bottom), filter and favourite buttons normal ToolButton size with outline icons (view-filter, rating-unrated / starred when active), "+" new chat as a small ToolButton or inside the menu. Copy sizes from /home/gusmunix/Developer/WhatsApp-Plasma/labs/kaidan/src/qml/RosterPage.qml header.
  4. Row date: "domingo, 6 de dezembro de 2026" steals the name's width. Use time for today, "Ontem" for yesterday, weekday short name within 7 days, short date (dd/MM/yy per locale) otherwise; the date never elides the name below ~60 % of the row.
- Tests: smoke ReadyPage/chats/ChatListPage with probe rows; date-format unit test in QML-free JS helper or Rust if formatted there. Commit per item.

### Task 17: Kaidan jump-to-latest and scrollbars
- Files: src/qml/chat/ChatPage.qml (timeline view only), src/qml/chats/ChatListPage.qml (scroll container only), src/qml/elements/MessageCounter.qml if reused.
- User words (verbatim): "o kaidan tem um jump to latest melhor, barra de rolagem melhores."
- Requirement: port Kaidan's jump-to-latest exactly (/home/gusmunix/Developer/WhatsApp-Plasma/labs/kaidan/src/qml/ChatPage.qml:525-575 and 700-770): round button with shadow floating bottom-right over the timeline, slides out of view when atYEnd (anchors.bottomMargin trick at :562), shows the unread counter badge (MessageCounter) on it, click = positionViewAtLatestMessage(); on open with unread messages, position at the first unread like :717-721. Scrollbars: use the Kaidan/Kirigami pattern — timeline and list inside QQC2.ScrollView / Kirigami.ScrollablePage so the Breeze overlay scrollbar is used (thin, auto-hiding, not covering bubbles or the row dates; no custom ScrollBar styling, no always-visible gutter like the current list). Keep Task 3 behaviour (opens at newest) and Task 15 (Esc, resizable list).
- Tests: smoke chat/ChatPage and chats/ChatListPage with 200 probe rows; probe asserting the button is hidden at end and visible after scrolling up. Commit per item.

### Task 18: Shell leftovers after Task 16 (live screenshot w4)
- Files: src/qml/nav/NavRail.qml (More row only), src/qml/chats/ChatDelegate.qml (date only), src/qml/chats/ChatListPage.qml (scroll container only), and wherever the row date string is produced (QML helper or src/store/names.rs / src/bridge/chat_list_model.rs) — find it first.
- Evidence: /home/gusmunix/Developer/WhatsApp-Plasma/labs/recon/screens/plasmazap-2026-12-08-w4.png.
  1. "> More" row is horizontally centred; it must be left-aligned exactly like Chats/Updates rows (same icon column, same label x, same height).
  2. The first row still shows "domingo, 6 de dezembro d…" — Task 16's short date did not reach the live app. Trace where that string is built (likely a Rust-side or a second QML formatter path used for rows within the last week) and make every row use: time for today, "Ontem" (i18n "Yesterday") for yesterday, short weekday within 7 days, short locale date otherwise. Add a test that covers the exact case "2 days ago".
  3. The chat list shows a permanent scrollbar gutter on the right; use the Kirigami/Breeze overlay scrollbar (ScrollablePage or QQC2.ScrollView with the default ScrollBar policy), like Kaidan RosterPage, so rows use full width.
- Tests: smoke + probe; date unit test. Commit per item.

## Wave 3 — message ops, rich messages, groups

Same enum rule as wave 2: new Command/ModelDelta/DomainEvent variants and actor match arms go in one contiguous block at the END.

### Task 19: Message operations (P3-2 + P3-4)
- Files: src/backend/message_ops.rs (new), src/backend/translate.rs (edit/revoke/reaction shapes), src/store/messages.rs (edits/reactions writers), src/backend/messages.rs + actor.rs (end blocks), src/bridge/message_model.rs (roles: edited, revoked, reactions, quoted*), src/qml/chat/MessageContextMenu.qml, src/qml/chat/Composer.qml (reply/edit modes), src/qml/chat/MessageDelegate.qml (edited marker, revoked placeholder, reactions row), src/qml/starred/StarredPage.qml.
- Requirement: recon P3-2 and P3-4 — edit (with "edited" marker), revoke for everyone ("This message was deleted"), delete for me, react (Kaidan reaction row/picker), reply/quote with quoted preview, forward to chats, star/unstar + Starred page, copy; incoming edits/revokes/reactions applied idempotently. Use crate APIs only as cited in recon. Kaidan visuals via the presentation map (04-CHAT.md).
- Tests: translate fixtures for edit/revoke/reaction; idempotent re-delivery; mock-link per op; smoke chat page.

### Task 20: Rich messages (P3-3)
- Files: src/backend/structured.rs (new), src/backend/translate.rs (poll/event/location/vcard/view-once shapes only — coordinate by appending), src/store/messages.rs (votes/responses writers + expiry sweep), src/qml/chat/content/{Poll,Event,Location,ContactCard,ViewOnce}Content.qml (new), src/qml/chat/AttachPopup entries.
- Requirement: recon P3-3 — render and create polls (vote, tally), events, location (static card + open in maps), contact cards, view-once (open once, then placeholder), disappearing-message timers (chat setting + expiry sweep). Replace "Unsupported message" previews for these types.
- Tests: poll create→vote→aggregate mock; view-once purge; expiry sweep unit test; smoke.

### Task 21: Groups (P4-1 + P4-2)
- Files: src/backend/groups.rs (new), src/store/groups.rs (new) + schema migration, src/backend/translate.rs (GroupUpdate → system rows, appended), src/backend/history.rs (intake), src/qml/info/GroupInfoDrawer.qml, src/qml/groups/*.qml (new: create, participants, invite, settings).
- Requirement: recon P4-1/P4-2 — group metadata + participants persisted, system messages for joins/leaves/subject changes, group info page (Kaidan details/GroupChatDetails visuals), create group, add/remove/promote/demote, invite link, settings (announce/locked), leave.
- Tests: create→invite→join mock; GroupUpdate idempotency; smoke group pages.

## Later waves (planned after wave 1 lands; IDs from recon/phases.md)
- Wave 2: U2 QML wiring (avatars in rows/header/rail), P2 media (P2-1..P2-4), P3-1 app-state chat actions.
- Wave 3: P3-2..P3-5 message ops/rich messages, P4 groups/communities.
- Wave 4: P5, P5b.
- Wave 5: P6 audio calls, P7 video/screen share, P8 install polish.
- Final: Claude Sonnet whole-branch critique → fix waves by Muse.
