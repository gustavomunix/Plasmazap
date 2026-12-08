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

## Wave 4 — updates, channels, contacts/profile, privacy, labels, scheduled, business, bots (P5/P5b)

Crate check against pinned whatsapp-rust v0.8.0 (Cargo.lock f326af6, ~/.local/share/cargo/git/checkouts/whatsapp-rust-6e26428647c827f3/f326af6): status/newsletter/contacts/profile/pictures/blocking/labels/quick-replies/business/bots facades exist (cited per task). Privacy: recon said raw-IQ only, but pinned crate HAS a Client facade — `src/client/iq_ops.rs:110 fetch_privacy_settings`, `:130 set_privacy_setting`, `:144 set_privacy_disallowed_list`; use it, no raw IQs. Scheduled: NO `src/features/scheduled.rs` and no `Scheduled*` events in pinned wacore events — protocol scheduling does not exist, so Task 33 is LOCAL scheduling only. Bots: only `src/features/bots.rs:37 list()` (display-only; Meta AI chat out of scope per macOS inventory) + `src/spam_report.rs:34 send_spam_report`. Passkey pairing (`src/passkey/flow.rs:417`) is OUT (needs platform authenticator UI; no wave-4 ask). Features follow WhatsApp macOS; look follows Kaidan (labs/kaidan/src/qml: details/, elements/ContactDelegate.qml, Avatar.qml) with Kirigami.Theme/Units and i18n everywhere.

Shared-enum rule for this wave: ONE early core lot (Task 22) adds every Command/ModelDelta variant, actor dispatch + crate-event match arms, mod wiring, schema/migrations, AppController props/invokables, ReadyPage/NavRail routing and handler stubs. Feature lots fill only their own stub/new files and NEVER touch src/backend/messages.rs, actor.rs, any mod.rs, store/schema.rs, store/migrations.rs, bridge/app_controller.rs or qml/ReadyPage.qml — so lots merge with no union conflicts. Crate-event intake arms delegate to `crate::backend::<mod>::on_<event>(...)` fns defined in each feature module (translate shapes for status/newsletter/business live in that same module, not shared translate.rs).

### Task 22: Wave-4 core wiring (enums, actor arms, schema, routing, stubs)
- Files: src/backend/messages.rs (end blocks only), src/backend/actor.rs (dispatch + crate-event arms only), src/backend/mod.rs, src/bridge/mod.rs, src/bridge/app_controller.rs, src/store/schema.rs, src/store/migrations.rs, src/store/mod.rs, src/qml/ReadyPage.qml, src/qml/nav/NavRail.qml; new stubs: src/backend/{status,newsletter,contacts,profile,privacy,labels,scheduled,business,bots,settings_sync}.rs, src/store/{status,newsletters,privacy,scheduled,business}.rs, src/bridge/{status_model,newsletter_model,privacy_model,scheduled_model,business_model,bots_model}.rs, src/qml/bots/BotsPage.qml, src/qml/business/BusinessPage.qml, src/qml/chat/ScheduledListPage.qml, src/qml/settings/BlocklistPage.qml, src/qml/updates/ChannelsPage.qml (PlaceholderMessage stubs).
- Interfaces (exact additions, one contiguous block at END of each enum): Command += PostStatusText{req_id:u64,body:String,background_argb:u32,font:i32,privacy:String}, PostStatusImage{req_id:u64,media_id:String,caption:String,privacy:String}, PostStatusVideo{req_id:u64,media_id:String,caption:String,privacy:String}, RevokeStatus{req_id:u64,status_id:String}, SetStatusPrivacy{req_id:u64,privacy:String}, SetStatusMute{jid:String,muted:bool}, FollowNewsletter{req_id:u64,jid:String}, UnfollowNewsletter{jid:String}, RefreshNewsletters{req_id:u64}, LoadNewsletterMessages{jid:String,before_ts_ms:i64,count:i32}, SendNewsletterReaction{jid:String,msg_id:String,emoji:String}, CreateNewsletter{req_id:u64,name:String,description:String}, UpdateNewsletter{req_id:u64,jid:String,name:String,description:String}, SearchContacts{req_id:u64,query:String}, SetSelfName{req_id:u64,name:String}, SetSelfAbout{req_id:u64,about:String}, SetSelfPhoto{req_id:u64,path:String}, RemoveSelfPhoto{req_id:u64}, SecurityCode{jid:String}, BlockUser{req_id:u64,jid:String}, UnblockUser{jid:String}, RefreshBlocklist{req_id:u64}, SetPrivacy{req_id:u64,category:String,value:String}, RefreshPrivacy{req_id:u64}, CreateLabel{req_id:u64,id:String,name:String,color:String}, DeleteLabel{label_id:String}, ApplyChatLabels{jid:String,label_ids:Vec<String>}, SetQuickReply{id:String,shortcut:String,body:String}, DeleteQuickReply{id:String}, ScheduleMessage{req_id:u64,chat:String,body:String,quoted_id:Option<String>,due_ts_ms:i64}, CancelScheduled{id:String}, ReportSpam{req_id:u64,jid:String}, RefreshBots{req_id:u64}, FetchBusinessProfile{jid:String}, FetchCatalog{jid:String,after:String}, FetchOrder{chat:String,msg_id:String}, SetLinkPreviewsDisabled{disabled:bool}. ModelDelta += StatusChanged{sender:String}, StatusPosted{req_id:u64,status_id:Option<String>,error:Option<ErrorCode>}, NewsletterChanged{jid:String}, NewsletterMessagesInserted{jid:String,rows:usize}, ContactSearchDone{req_id:u64}, SelfProfileChanged, SecurityCode{jid:String,code:String}, BlocklistChanged, PrivacyChanged, LabelsChanged, QuickRepliesChanged, ScheduledChanged{chat:String}, BotsChanged{req_id:u64,error:Option<ErrorCode>}, BusinessChanged{jid:String}, OrderReady{chat:String,msg_id:String}. DomainEvent: no new variants (status/newsletter messages ride existing MessageReceived; crate events handled in actor arms).
- Actor: one match arm per Command delegating to stub fn `crate::backend::<m>::handle_command(cmd, &link, &store_tx) -> Result<Option<ModelDelta>, ErrorCode>` (stub returns Unsupported); crate-event arms for StatusPrivacyUpdate, UserStatusMuteUpdate, NewsletterLiveUpdate, IdentityChange, ContactUpdated, BusinessStatusUpdate, LabelEditUpdate, LabelAssociationUpdate, MessageLabelAssociationUpdate, QuickReplyUpdate, FavoritesUpdate, UnarchiveChatsSettingUpdate delegating to `on_<event>(ev, &store) -> Option<ModelDelta>` stubs. AppController: qproperties self_name/self_about/self_status_text (QString, empty default) + invokables setSelfName(QString), setSelfAbout(QString), setSelfPhoto(QString url), removeSelfPhoto(), securityCode(QString jid), refreshBlocklist(), refreshPrivacy(), setPrivacy(QString,QString), reportSpam(QString), refreshBots(), setLinkPreviewsDisabled(bool) — each sends the matching Command. Schema migration (next number after existing max in migrations.rs): tables statuses(status_id PK,sender_jid,ts_ms,kind,body,media_id,privacy,revoked,expired), status_mutes(jid PK), newsletters(jid PK,name,description,invite_code,subscribers,picture_id,role), blocked(jid PK,ts_ms), privacy_cache(category PK,value), scheduled_local(id PK,chat,body,quoted_id,due_ts_ms,done), quick_replies(id PK,shortcut,body), business_profiles(jid PK,name,description,cover_id), catalog_products(id PK,jid,title,price_text,image_url), settings_kv(key PK,value). Newsletter messages reuse existing chats/messages tables (chat kind=newsletter).
- Tests first: `w4_schema_tables_exist` (all tables above), `w4_core_commands_dispatch_to_stubs` (FakeLink: PostStatusText yields StatusPosted{error:Unsupported}, no panic). Run: gate (below). Commit: "core: wave-4 commands, schema and routing".

Gate (every task): `nix develop -c bash -c 'cargo build --locked && cargo clippy --all-targets -- -D warnings && cargo test'` plus `QT_QPA_PLATFORM=offscreen QT_FORCE_STDERR_LOGGING=1 timeout 15 ./target/debug/whatsapp-plasma --smoke-page=<page>` for each touched page: SMOKE line, zero QML warnings, exit 0.

### Task 23: Status backend and store (P5-1 backend)
- Files: src/backend/status.rs, src/store/status.rs, src/bridge/status_model.rs (fill Task-22 stubs; no other files).
- Crate (verify params at line before calling): `src/features/status.rs:131 send_text`, `:160 send_image` (caller uploads first via client.upload + JPEG thumb), `:186 send_video`, `:231 revoke` (same recipient set as post), `:68 with_privacy(StatusPrivacySetting)`; mute via `src/features/chat_actions.rs:778 set_user_status_mute`. Incoming statuses arrive as messages with remote_jid `status@broadcast` (crate test src/features/status.rs:439): translate in this module (`fn translate_status_message(m:&ReceivedMessage)->Option<StatusRow>`), skip expired (>24h) and revoked. Events: StatusPrivacyUpdate (wacore events.rs:320) → persist audience; UserStatusMuteUpdate (:280) → status_mutes.
- Interfaces: status_model roles senderJid,senderName,avatarUrl,statusId,kind,body,mediaUrl,tsMs,seen,muted (selfStatus section first); invokables postText(QString body,int bg,int font,QString privacy), postImage(QString mediaId,QString caption,QString privacy), postVideo(...), revoke(QString statusId), setMute(QString jid,bool), markSeen(QString senderJid). Store fns: upsert_status(&StatusRow), revoke_status(id), set_muted(jid,bool), list_active_senders()->Vec<SenderSummary>.
- Tests first: `status_post_view_revoke_mock` (FakeLink: post text → row listed → revoke → revoked flag), `status_expired_rows_excluded`, `status_mute_persists`. Smoke: updates/UpdatesPage still loads. Commit: "feat: status backend, store and model".

### Task 24: Updates page, story viewer and status composer (P5-1 QML)
- Files: src/qml/updates/UpdatesPage.qml (rewrite stub), src/qml/updates/StoryViewer.qml (new), src/qml/updates/StatusComposer.qml (new).
- Requirement: WhatsApp macOS Updates = status ring list; look = Kaidan tokens (Kirigami.Theme/Units, Avatar with ring via Kirigami.Avatar + outline, Heading fonts, i18n). Sections: "My status" (self row + add), recent updates, muted (collapsed, unmute action). StoryViewer: full-page timed segments (Kirigami.ProgressBar per segment, tap zones prev/next, pause on hold, Esc/back closes, markSeen on first frame, sender header with avatar+name+time, reply field disabled in v1 if no reply path — omit, do not fake). StatusComposer: Kirigami.Dialog text mode (body + background/font pickers from theme-safe palette roles only) and media mode attaching via file dialog → postImage/postVideo; privacy selector (contacts/contacts-except/select via existing audience model strings). No hardcoded colours: status background choices are protocol argb values, exposed as theme-independent swatches only here with a comment citing that exception.
- Interfaces: consumes StatusModel from Task 23 (model roles + invokables as listed); signals: none new (page-local).
- Tests: smoke updates/UpdatesPage, updates/StoryViewer, updates/StatusComposer with probe ListModel rows (text/image/video/muted); probe asserts viewer Timer advances and closes at end. Commit per component: "ui: updates status list", "ui: story viewer and composer".

### Task 25: Newsletters backend and store (P5-2 backend)
- Files: src/backend/newsletter.rs, src/store/newsletters.rs, src/bridge/newsletter_model.rs (fill stubs; no other files).
- Crate: `src/features/newsletter.rs:462 list_subscribed`, `:482 get_metadata`, `:498 create`, `:531 join`, `:554 leave`, `:576 update`, `:823 subscribe_live_updates`, `:850 send_reaction`, `:1053 get_messages` (verify params at line). Event NewsletterLiveUpdate (wacore events.rs:296) → upsert message + NewsletterChanged. Channel messages stored in existing messages table with chat jid = newsletter jid and chats.kind='newsletter' (Task-22 schema); translate shapes in this module.
- Interfaces: newsletter_model roles jid,name,description,subscriberCount,avatarUrl,role,lastTsMs,preview; invokables refresh(), follow(QString jid), unfollow(QString jid), create(QString name,QString desc), update(QString jid,QString name,QString desc), loadMessages(QString jid), react(QString jid,QString msgId,QString emoji). Store fns: upsert_newsletter(&NewsletterRow), delete_newsletter(jid), list_newsletters()->Vec<NewsletterRow>. Admin create/update only called for owned channels (role from metadata); followers get read-only timeline + reactions.
- Tests first: `newsletter_join_live_leave_mock` (join → live update inserts message → leave removes row), `newsletter_metadata_persists`, `newsletter_reaction_mock`. Commit: "feat: newsletters backend, store and model".

### Task 26: Channels QML (P5-2 QML)
- Files: src/qml/updates/ChannelsPage.qml (new: subscribed list + discover-by-metadata/join field + create dialog for owned), src/qml/updates/ChannelPage.qml (new: read-only timeline reusing chat bubble look without composer, reaction button row, poll rendering via existing PollContent if present else plain tally text).
- Requirement: WhatsApp macOS channels (follow/unfollow, read-only timeline, reactions/polls; admin create/edit for owned); look Kaidan (roster-style rows from labs/kaidan RosterItemDelegate spacing, Kirigami.Avatar, no composer chrome, "Follow"/"Following" actions, i18n, Theme/Units). Routing: fill the Task-22 stub src/qml/updates/ChannelsPage.qml (already routed from ReadyPage/NavRail by core); do NOT edit UpdatesPage.qml (lot W4-A owns it).
- Interfaces: consumes NewsletterModel from Task 25; signals: channelOpened(QString jid).
- Tests: smoke updates/ChannelsPage, updates/ChannelPage with probe rows (text/reaction/poll); zero warnings. Commit: "ui: channels list and timeline".

### Task 27: Contacts search, self profile and security code backend (P5-3 backend)
- Files: src/backend/contacts.rs, src/backend/profile.rs, src/store/contacts.rs (writers only), src/bridge/contact_model.rs (search invokables + security-code property only). No other files.
- Crate: `src/features/contacts.rs:150 is_on_whatsapp`, `:231 get_user_info`, `:291 find_by_username`; `src/features/profile.rs:222 set_push_name`, `:141 set_status_text`, `:265 set_profile_picture` (+`:280 remove_profile_picture`) — verify params at line; avatar fetch reuses Task-5 cache (src/store/avatars.rs, do not duplicate); `src/features/signal.rs:876 security_code`. Events: IdentityChange (wacore events.rs:289) → notice row/delta, ContactUpdated (:259) → name/about refresh via get_user_info then store upsert. Never log names/numbers.
- Interfaces: backend fns `search_contacts(link,query)->Vec<ContactHit{jid,name,about,avatar_url}>` (phone → is_on_whatsapp; contains '@'/username → find_by_username; else store prefix search), `set_self_name/about/photo/remove`, `security_code(link,jid)->String` (numeric grouped per crate format). AppController props/invokables already declared in Task 22 (self_name/self_about/self_status_text, setSelfName/About/Photo, removeSelfPhoto, securityCode) — wire handlers here, emit SelfProfileChanged/SecurityCode deltas. ContactModel += invokable search(QString query) feeding existing roles + signal searchDone(after ContactSearchDone delta).
- Tests first: `is_on_whatsapp_search_mock` (phone hit + miss), `username_search_mock`, `self_profile_edit_mock` (name/about/photo each emit SelfProfileChanged and persist), `security_code_formats_groups`, `identity_change_notice_once` (idempotent). Commit per sub-feature.

### Task 28: Contact info, own-profile edit and new-chat search QML (P5-3 QML)
- Files: src/qml/info/ContactInfoDrawer.qml, src/qml/info/ContactInfoContent.qml (real drawer, replacing placeholder), src/qml/settings/AccountPage.qml (self name/about/photo edit), src/qml/chats/NewChatDialog.qml (live contact search while typing).
- Requirement: WhatsApp macOS contact profile (avatar, name, about, phone, business verified badge if BusinessStatusUpdate seen, security-code row opening a Kirigami.Dialog with the numeric code, block/report entries calling Task-22 AppController invokables — buttons only, pages land in Tasks 30/35); own profile edit via Kirigami FormCard (name field, about field, photo pick/remove with Kirigami.Avatar preview, save on accepted). Look: Kaidan details/ + elements/ContactDelegate.qml spacing and Avatar; Theme/Units, i18n, Escape closes dialogs.
- Interfaces: consumes AppController props/invokables (Task 27) + ContactModel.search; signals: chatOpened(QString jid) unchanged.
- Tests: smoke info/ContactInfoDrawer, settings/AccountPage, chats/NewChatDialog with probe rows (contact found/not-found, business badge); probe asserts security-code dialog opens. Commit per page.

### Task 29: Privacy and blocking backend (P5-4 backend)
- Files: src/backend/privacy.rs, src/store/privacy.rs, src/bridge/privacy_model.rs (fill stubs; no other files).
- Crate: `src/features/blocking.rs:67 block`, `:79 unblock`, `:97 get_blocklist`, `:110 is_blocked`; privacy on Client: `src/client/iq_ops.rs:110 fetch_privacy_settings`, `:130 set_privacy_setting(PrivacyCategory,PrivacyValue)`, `:144 set_privacy_disallowed_list` (categories Last/Profile/Status/GroupAdd support disallowed lists; validate with PrivacyCategory::is_valid_value). No raw send_node IQs (pinned facade supersedes recon).
- Interfaces: privacy_model roles jid,name,avatarUrl,blockedTsMs (blocklist) + settings map category→value via invokables refreshSettings(), setSetting(QString category,QString value), block(QString jid), unblock(QString jid), refreshBlocklist(). Store fns: replace_blocklist(Vec<String>), set_blocked(jid,bool), set_privacy(category,value), privacy_all()->Vec<(String,String)>. Block/unblock also clear any open-chat presence locally (store-only, no UI file edits).
- Tests first: `blocklist_block_list_unblock_mock`, `privacy_fetch_and_set_mock` (valid combo passes, invalid combo rejected before IQ), `blocklist_persists_across_reopen`. Commit: "feat: blocking and privacy settings backend".

### Task 30: Privacy settings and blocklist pages (P5-4 QML)
- Files: src/qml/settings/PrivacyPage.qml (rewrite placeholder), src/qml/settings/BlocklistPage.qml (fill Task-22 stub).
- Requirement: WhatsApp macOS Privacy (last seen & online, profile photo, about, status, groups who-can-add, read receipts, disappearing default excluded — owned by Task 20 timers) as Kirigami FormCard combo rows bound to PrivacyModel; Blocked contacts page (list, tap → unblock action, empty state PlaceholderMessage im-ban-user). Look Kaidan settings spacing (labs/kaidan details/Settings* patterns), Theme/Units, i18n, Breeze icon names verified in labs/breeze-icons before use.
- Interfaces: consumes PrivacyModel invokables from Task 29; signals: none new.
- Tests: smoke settings/PrivacyPage, settings/BlocklistPage with probe rows (blocked + empty); probe asserts combo change calls setSetting. Commit: "ui: privacy settings and blocklist pages".

### Task 31: Labels and quick replies backend (P5-5 backend)
- Files: src/backend/labels.rs, src/store/labels.rs (writers for existing labels/chat_labels/message_labels tables), src/bridge/chat_list_model.rs (label roles + filter invokable ONLY in this wave). No other files.
- Crate: `src/features/labels.rs:257 view`, `:287 create_label` (pinned crate has NO write_label — update path: verify at line whether create with existing id updates; if view-only, ship create/delete/apply and mark rename out), `:328 delete_label`, `:351 add_chat_label` (+remove at :360), `:381 add_message_label` (+remove :392); `src/features/quick_replies.rs:103 set_quick_reply`, `:161 delete_quick_reply`. Events: LabelEditUpdate (events.rs:282), LabelAssociationUpdate (:283), MessageLabelAssociationUpdate (:308), QuickReplyUpdate (:309) → store writers idempotent.
- Interfaces: chat_list_model roles += labelNames (QStringList), labelColors; invokables setLabelFilter(QString labelId), labels()→store list via ModelDelta::LabelsChanged re-read. Backend fns create_label/delete_label/apply_chat_labels/set_quick_reply/delete_quick_reply mirroring Task-22 Commands. Store fns: upsert_label(&LabelRow), delete_label(id), set_chat_labels(jid,&[String]), quick_reply_upsert/list/delete.
- Tests first: `label_crud_mock` (create→apply→view→delete), `label_events_idempotent` (replayed LabelAssociationUpdate no duplicate), `quick_reply_set_delete_mock`. Commit: "feat: labels and quick replies backend".

### Task 32: Label chips, label filter and composer quick replies QML (P5-5 QML)
- Files: src/qml/labels/LabelEditor.qml (new: create/rename/delete dialog + per-chat apply sheet), src/qml/chats/ChatDelegate.qml (chip row only), src/qml/chat/Composer.qml (quick-reply popup only). No other files.
- Requirement: WhatsApp macOS labels (color dot + name chips on chat rows, filter by label from list filter menu — ChatListPage.qml NOT edited here; filter entry is the model invokable + delegate chips in v1, menu wiring deferred note) and quick replies (typing `/shortcut` in composer opens popup, Enter inserts body, not sent). Look Kaidan chips (labs/kaidan elements/ chips spacing), Theme/Units, i18n; verify Breeze `tag` icon exists in labs/breeze-icons first.
- Interfaces: consumes ChatListModel label roles/invokable (Task 31) + AppController-free store read for quick replies via MessageModel-adjacent new model? No: quick-reply list exposed by chat_list_model invokable `quickReplies()` returning QVariantList — add here if Task 31 missed it, in chat_list_model.rs only.
- Tests: smoke chats/ChatListPage (probe rows with/without labels), chat/ChatPage (probe `/` popup); zero warnings. Commit: "ui: label chips and quick replies".

### Task 33: Scheduled messages — LOCAL scheduling only (P5b-1, crate gap)
- Crate verdict: pinned v0.8.0 has NO scheduled facade and NO Scheduled* events (no src/features/scheduled.rs; recon P5b-1 assumed a newer crate). WhatsApp-protocol scheduling is therefore OUT; this task ships local scheduling with documented divergence from macOS (server-side there): message sends from this device at due time; if the app is closed at due time it sends on next launch; cancelled/editing is local-only.
- Files: src/backend/scheduled.rs, src/store/scheduled.rs, src/bridge/scheduled_model.rs, src/qml/chat/ScheduleDialog.qml (new), src/qml/chat/ScheduledListPage.qml (fill stub — per-chat pending list with cancel), src/qml/chat/Composer.qml (clock-button hunk ONLY; sequential after Task 32, see lot table).
- Interfaces: backend owns a tokio interval sweep in actor startup hook added by Task 22 stub (`pub async fn run_due_sweep(...)` called from existing actor loop tick — fill body here, actor.rs untouched): due rows → existing send path (Command::SendText equivalent via internal send fn) → mark done → ModelDelta::ScheduledChanged{chat}. ScheduleMessage persists row (scheduled_local) + ScheduledChanged; CancelScheduled deletes pending row. scheduled_model roles id,chat,body,dueTsMs,quotedId; invokables schedule(QString chat,QString body,QString quotedId,qint64 dueTsMs), cancel(QString id). ScheduleDialog: Kirigami.Dialog date/time pickers (no hardcoded sizes), "Schedule send" i18n.
- Tests first: `scheduled_fires_when_due` (tokio paused time: advance → send path invoked once), `scheduled_cancel_prevents_send`, `scheduled_overdue_sends_on_launch`. Smoke chat/ScheduledListPage + chat/ChatPage probe. Commit: "feat: local scheduled messages".

### Task 34: Business info display — profile, catalog, orders (P5b-2, display-only)
- Files: src/backend/business.rs, src/store/business.rs, src/bridge/business_model.rs, src/bridge/message_model.rs (orderId/orderStatus roles ONLY), src/qml/business/BusinessPage.qml (fill stub), src/qml/chat/content/OrderContent.qml (new), src/qml/chat/MessageDelegate.qml (order-card hook ONLY).
- Crate: `src/features/business.rs:492 get_catalog`, `:521 get_collections`, `:701 get_order` (verify params at line); event BusinessStatusUpdate (wacore events.rs:290) → profile refresh. Scope = DISPLAY: business profile card (name/about/cover/avatar), catalog + collections browser, order card in timeline. Own-business edit (`:723 update_profile`, `:736 set_cover_photo`) is OUT (no business-account onboarding in wave 4; note for later wave).
- Interfaces: business_model roles jid,name,description,coverUrl + product roles id,title,priceText,imageUrl; invokables fetchProfile(QString jid), fetchCatalog(QString jid,QString after); order detail via FetchOrder → OrderReady delta, MessageModel roles orderId (QString), orderStatus (QString). Translate order messages in backend/business.rs (`fn translate_order(m)->Option<OrderCard>`), never shared translate.rs. Store fns: upsert_business_profile, upsert_products, get_profile(jid).
- Tests first: `business_catalog_mock` (profile+collections+products cached/read), `order_translate_fixture` (order message → card fields), `business_status_event_refresh_once`. Smoke business/BusinessPage + chat probe with order row. Commit: "feat: business profile, catalog and order display".

### Task 35: Bots list (display-only) and spam report (P5b-3 scoped)
- Crate verdict: bots facade is list-only (`src/features/bots.rs:37 list()->Result<BotList,IqError>`); there is no bot-chat surface in scope (Meta AI out per macOS inventory §3.1). Ship: bots directory page (entries display-only, chat-opening NOT faked) + spam report action. Passkey onboarding OUT (see wave header).
- Files: src/backend/bots.rs, src/bridge/bots_model.rs (no store file: transient directory, refreshed on demand), src/qml/bots/BotsPage.qml (fill stub). No other files (spam button already wired in Task 28 via AppController.reportSpam from Task 22).
- Crate: `src/spam_report.rs:34 send_spam_report` (verify params at line before calling; map crate report-type enum to ReportSpam{req_id,jid} with default type, document choice in code comment).
- Interfaces: bots_model roles jid,name,avatarUrl,description; invokable refresh() → RefreshBots → BotsChanged delta. Backend: refresh_bots cached in-memory only; report_spam(link,jid) handler for ReportSpam.
- Tests first: `bots_list_mock` (FakeLink list → model rows), `spam_report_mock` (one IQ, correct jid; error maps to BotsChanged-independent SendResult-style delta — assert no panic + error surfaced). Smoke bots/BotsPage probe. Commit: "feat: bots directory and spam report".

### Task 36: Settings-sync intake and link-preview toggle (P5b-4)
- Files: src/backend/settings_sync.rs (fill stub), src/qml/settings/GeneralPage.qml (link-preview toggle ONLY). No other files.
- Crate: `src/features/app_state_settings.rs:127 set_link_previews_disabled` (only setter in pinned crate — other app-state settings are event-intake only); events FavoritesUpdate (events.rs:319) → existing favorites path via store chats writer (this module calls store fn directly, idempotent upsert), UnarchiveChatsSettingUpdate (:323) → settings_kv `unarchive_chats`. Sticker favorites/recents: pinned stickers facade exposes no favorites API (checked: no pub async fn in src/features/stickers.rs matching) → OUT, note in commit body.
- Interfaces: backend fns `on_favorites_update(ev,&store)`, `on_unarchive_setting(ev,&store)`, `set_link_previews_disabled(link,bool)` for Task-22 Command; GeneralPage toggle row bound via AppController invokable added in Task 22? Task 22 did not declare it — GeneralPage calls AppController.setLinkPreviewsDisabled(bool) declared in Task 22.
- Tests first: `settings_events_idempotent` (replay both events → single KV/favorite state), `link_previews_toggle_mock`. Smoke settings/GeneralPage. Commit: "feat: settings sync intake and link-preview toggle".

Wave-4 lots (W4-C = Task 22 first; then A/B/C/D/E/G/H in parallel; F after E — single Composer.qml hunk):

| Lot | Tasks | Files (exclusive) |
|---|---|---|
| W4-C core | 22 | backend/messages.rs, backend/actor.rs, backend/mod.rs, bridge/mod.rs, bridge/app_controller.rs, store/{schema,migrations,mod}.rs, qml/ReadyPage.qml, qml/nav/NavRail.qml + all stubs |
| W4-A status | 23, 24 | backend/status.rs, store/status.rs, bridge/status_model.rs, qml/updates/{UpdatesPage,StoryViewer,StatusComposer}.qml |
| W4-B channels | 25, 26 | backend/newsletter.rs, store/newsletters.rs, bridge/newsletter_model.rs, qml/updates/{ChannelsPage,ChannelPage}.qml |
| W4-C2 contacts | 27, 28 | backend/{contacts,profile}.rs, store/contacts.rs, bridge/contact_model.rs, qml/info/{ContactInfoDrawer,ContactInfoContent}.qml, qml/settings/AccountPage.qml, qml/chats/NewChatDialog.qml |
| W4-D privacy | 29, 30 | backend/privacy.rs, store/privacy.rs, bridge/privacy_model.rs, qml/settings/{PrivacyPage,BlocklistPage}.qml |
| W4-E labels | 31, 32 | backend/labels.rs, store/labels.rs, bridge/chat_list_model.rs, qml/labels/LabelEditor.qml, qml/chats/ChatDelegate.qml, qml/chat/Composer.qml |
| W4-F scheduled | 33 | backend/scheduled.rs, store/scheduled.rs, bridge/scheduled_model.rs, qml/chat/{ScheduleDialog,ScheduledListPage,Composer}.qml (Composer after W4-E) |
| W4-G business | 34 | backend/business.rs, store/business.rs, bridge/{business_model,message_model}.rs, qml/business/BusinessPage.qml, qml/chat/content/OrderContent.qml, qml/chat/MessageDelegate.qml |
| W4-H bots/settings | 35, 36 | backend/{bots,settings_sync}.rs, bridge/bots_model.rs, qml/bots/BotsPage.qml, qml/settings/GeneralPage.qml |

Out of scope (pinned-crate gaps, do not fake): protocol scheduled messages (Task 33 local-only), bot chat features beyond directory (Task 35), passkey onboarding, own-business profile/catalog editing (Task 34 display-only), sticker favorites/recents (Task 36), newsletter poll-create for followers (admin-only per crate), label rename if create-with-id is not an update in pinned crate (verify in Task 31).
