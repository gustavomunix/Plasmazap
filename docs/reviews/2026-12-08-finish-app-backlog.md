# Finish-app backlog (minors deferred by reviews)
- Task 9: status ticks sent/delivered/read in chat rows need a `lastMessageStatus` role on ChatListModel; read tint with Theme.linkColor.
- Task 9: REACTION_LABEL / POLL_LABEL previews built in Rust are not translatable — move labels to QML i18nc keyed by a `lastMessageKind` role.

## Final review (MVP)

Triage of `.superpowers/sdd/2026-12-08-finish-app/reviews/final/{backend,bridge,ui,docs}.md` (2026-12-08). Critical/Important items verified against code live in fix-wave briefs F5a–F5e (merge order: F5-order.md). This section holds every Minor, duplicates merged, plus Importants scoped out of the F5 wave with reasons. Triage corrections: BR-I3 and UI-I9 downgraded (below); DOC-C1's bridge file dropped (bridge logs verified identifier-free); BE-I1 detail corrected (`refresh_names` already runs after `Connected` emits).

### Scoped out of F5 (was Important)

- BR-I3 latent `&Connection`-across-signals UB (`store/mod.rs:106-136`, all `*_model.rs`): no reachable path today — `openDatabase` has zero QML callers (grep) and `forget_db` runs only on queued deltas. Post-MVP: `with_conn` scoped API / end connection scope before `begin_*`/`end_*`/`data_changed`.
- UI-I9 async chat open + per-row `JSON.parse(richData)`: verified partial false positive — open loads one 20-row page (`message_model.rs:27,611`, batched enrich), not full history. Residual: GUI-thread page load + delegate JSON.parse (`MessageDelegate.qml:88-97`). Post-MVP: parsed-variant role / async open.
- DOC-I6 peer business catalog always errors (`business.rs:162`): pinned crate has no visitor-token source; honest error stays. Revisit when upstream adds a token path; cursor/"load more" pagination with it.
- DOC-I4 / UI-I2 poll vote + event RSVP sends: no `Command`, no session wrapper, poll secret handling unverified (crypto helpers in `structured.rs` unused). F5d disables the buttons honestly. Needs crate Polls API verification first.
- DOC-I3 media re-forward: F5a blocks media forwards with an explicit error instead of caption-as-text. True reupload (decrypt cached media → `upload_new` → media send) post-MVP. (Was also BE-M2.)
- BE-I1 remainder: full spawn-per-command actor refactor. F5a lands Connected-first only; `SendText` stays serial by design.
- Merged into the wave, not backlog: DOC-M6 (= BE-I6 scheduled sweep, F5a); UI-M3 presence *bind* (typing subtitle, F5d — `peerOnline`/presenceText sourcing still needs a model property if wanted); BE-M2 text-only half (explicit error, F5a).

### Backend minors (BE-M1–M10)

- BE-M1 Revoked bodies retained: `apply_revoke` keeps body/blob/FTS (`store/messages.rs:498-510`) — clear body+blob on revoke.
- BE-M3 Thumbnail decode under DB lock (`backend/media.rs:388-394`) — compute before locking.
- BE-M4 FTS query verbatim, `search_messages` has no caller (`store/messages.rs:660-672`) — quote tokens; wire or remove search.
- BE-M5 Alias migration non-transactional + omits `scheduled_local`/`blocked`/`status_mutes` (`store/chats.rs:340-558`) — wrap in txn, complete table list.
- BE-M6 Registry edge cases: plaintext phone in `accounts.json` (`accounts.rs:54-67`), corrupt registry resets empty (`:93-102`), `remove_account` deletes before saving (`:137-149`).
- BE-M7 = BR-M1 Archived chats stay in All list (`store/chats.rs:773` `1 = 1`; `chat_list_model.rs:759-765` updates in place) — hide archived unless Archived filter; decide Unread/Favorites/Groups too.
- BE-M8 Dead helpers: `apply_server_ack`/`apply_receipt_to_status` (tests only), `search_messages`, `set_typing` — remove or wire (ticks derive from receipts table).
- BE-M9 `MessagesInserted` counts batch not inserts (`actor.rs:1454-1494`) — harmless extra reloads.
- BE-M10 Session event workers write DB synchronously in crate callback (`session.rs:183-233`); bursts can drop events, surfaced only on next event.

### Bridge minors (BR-M1–M11; M1 merged above)

- BR-M2 Status-media upload correlation can pick a foreign file (`status_model.rs:245-270` settles on preceding `MediaReady` under concurrent uploads) — echo media id/req_id in the result delta (backend+bridge).
- BR-M3 Starred list never gains rows while open (`message_model.rs:636-644` update-only) — insert path or reload on `MessageStarred`.
- BR-M4 `setSelfPhoto` doesn't percent-decode (`app_controller.rs:471-478`; QML passes `file://` URL) — mirror StatusComposer's decode / `QUrl::toLocalFile`. Same for `format!("file://{p}")` at `message_model.rs:418`.
- BR-M5 Thumbnails cloned as base64 `data:` URLs per role access (`message_model.rs:51-54,421-426,890`) — serve `file://` cache paths like `mediaUrl`.
- BR-M6 Second launch exits silently (`main.rs:98-103`) — D-Bus-raise the running window or notify via tray.
- BR-M7 Smoke temp dirs leak; engine-failure path skips actor shutdown wait (`main.rs:80-90,152-182`) — `remove_dir_all` on exit, share shutdown tail.
- BR-M8 Dead invokables `AppController.clearError`/`refreshPrivacy` — no QML caller; remove or wire.
- BR-M9 Tray FFI has no thread guard (`tray.cpp:145-149`) — add GUI-thread assert; Show/Hide strings hard-code display name (`tray.cpp:130-131`).
- BR-M10 Contact search reloads full table per keystroke (`contact_model.rs:88-110,532-550`) — SQL-side filter when counts grow (QML debounce bounds it today).
- BR-M11 Hub fan-out clones every event per sink (`messages.rs:739-743`); dead sinks delay cleanup — revisit if volume grows (shared sink).

### UI minors (UI-M1–M9)

- UI-M1 Ticks as glyphs + raw status in a11y name (`MessageDelegate.qml:436-437`, `PollContent.qml:79`) — Breeze `Kirigami.Icon` emblems + localised state strings.
- UI-M2 = DOC-M12(part) Raw quoted ID shown to user (`ChatPage.qml:411-414`, `Composer.qml:237`, `ReferencedMessage.qml:48`, `MessageDelegate.qml:74`) — pass delegate body snippet through `replyRequested` (media-quote preview included).
- UI-M4 Rail footer shows own phone number (`ReadyPage.qml:533` binds `phoneNumber`) — bind self name, fall back to "You".
- UI-M5 Minimum window 1024×640 defeats narrow shell (`Main.qml:27-28`; Kaidan 300×300) — lower minimum or document desktop-only.
- UI-M6 Search field Enter does nothing, `currentIndex:-1` (`ChatListPage.qml:283,130-140,305` delegate-local filter); Starred rows not clickable (`StarredPage.qml:34-82`) — Enter opens first match, model-side filter, starred click jumps to message.
- UI-M7 Silent-success posting (`StatusComposer.qml:169-178`, `ChannelsPage.qml:128-131`, `ChannelPage.qml:112-126` optimistic) — await model result, show `InlineMessage` errors. (Overlaps DOC-M9 discover/follow items.)
- UI-M8 One-liners: `VideoContent.qml:107-121` Play icon on thumbnail-only; `StoryViewer.qml:172-178,29` no `AudioOutput` + fixed 5 s clock; `AudioContent.qml:116-122` seek binding fight + overlapping playback; `EventContent.qml:93-101` join link not clickable; `ScheduledListPage.qml:82` raw JID subtitle; `PrivacyPage.qml:109` "My contacts except…" picker absent (= DOC-M8 part); `GeneralPage.qml:14,59-65` `linkPreviewsDisabled` never loaded (= DOC-M9 toggle); `AccountPage.qml:80-98` save-on-Enter only; `ContactInfoContent.qml:163` Block snapshot never refreshes; `UpdatesPage.qml:383-384` reads snake `self_name/self_avatar_url` on camelCase singleton → blank own-row fallback; `NewChatDialog.qml:108-109` single-locale placeholder/dialable hint.
- UI-M9 Honest stubs (not defects): calls/communities/media placeholders and disabled header call/search state their phase; rail entries still lead to empty pages — revisit when those phases land (see DOC-M10).

### Docs minors (DOC-M1–M12; DOC-M6 merged into F5a; media-quote part of DOC-M12 merged into UI-M2 above)

- DOC-M1 = pre-existing backlog above, both still open: no `lastMessageStatus` role (one tick for all own messages, no read tint); `REACTION_LABEL`/`POLL_LABEL` hard-coded English (`names.rs:286,288,309-310`) — add `lastMessageKind`, QML `i18nc` + `Theme.linkColor` tint.
- DOC-M2 Long dates in day headers: 3-arg `Qt.formatDate(day, Qt.locale(), fmt)` at `ChatPage.qml:84,109`, `ChannelPage.qml:63,87` (F5d/F5e rewrite those functions for M-I21 — switch to 2-arg form then; listed here so it isn't lost if the rewrite differs).
- DOC-M3 Name-resolution residuals: stale push name blocks refresh (`names.rs:96-105` rank 40); `ContactNumberChanged`/`ContactSyncRequested` unhandled; `GroupUpdate.participant_pn` unconsumed — provenance column + event handlers + group intake.
- DOC-M4 System rows render as bubbles (`translate.rs:1004` kind `system`, no centered style); `InvitePage` reset has no Command (F5e leaves it disabled); join-by-link stub chat empty name until echo.
- DOC-M5 Status privacy setter local-only, never called by composer (`status.rs:789-798`), no deny/allow picker; no background/font/duration roles (`status_model.rs:24-33`, StoryViewer fixed 5 s — overlaps UI-M8 StoryViewer); video statuses without thumbnail have none (`status.rs:517-538`).
- DOC-M7 Tray badge counts locked (and archived) unread (`store/chats.rs:953` `SUM(unread)`) — exclude `locked=1`, decide archived (locked-chat counts leak to tray).
- DOC-M8 Privacy/block residuals: "Contacts except…" editor absent, generic `Internal` error text (`actor.rs:1164`); `contacts.rs:31` upsert can clear local block mirror on refresh; predefined-label rename drops wire fields (no `predefined` in `labels.rs`).
- DOC-M9 Channels/business/bots display gaps: newsletter live events counters-only → `ts=0` placeholder rows (`newsletter.rs:19,718`), avatar CDN path not URL (`:235,248`), poll counts not persisted (`:21`); discover-by-ID blind follow (overlaps UI-M7); bots description/avatar always empty + context-free spam report (`bots.rs:54-55`, `session.rs:1196-1218`); link-preview toggle never loads stored state (= UI-M8 GeneralPage). (`FetchOrder` UI is in-wave: F5c/F5d.)
- DOC-M10 Calls + in-chat search disabled, honest stubs (`ChatPage.qml:226,236,248,276-292`) — wave-5/out-of-MVP; residual risk only: wide-mode Esc/drag and column widths never visually confirmed offscreen.
- DOC-M11 Unread badge inflates when paging older messages (`ChatPage.qml:451-472` index-based `_readBaseline`) — anchor baseline to ts/msgId.
- DOC-M12 Docs/harness drift: `CHANGELOG.md:47-48` stale ("message ops land next update" — landed) and `:53-56` understates media/groups dead-ends (fix wording when F5 lands); dialog-root pages fail `--smoke-page` harness (`main.rs:55` vs `NewChatDialog`/`StatusComposer` Dialog roots) — harness coverage hole; `cargo fmt --check` flags `store/chats.rs:127` drift at HEAD; empty self-name edit returns generic `Internal` (`profile.rs:27-29`).


