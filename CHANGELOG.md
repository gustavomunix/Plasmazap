# Changelog

## MVP — "Daily driver" (2026-12-09)

Same run, fix waves F1–F5 and wave 4. Every agent ran on Muse (`muse-spark-1.3-contributor` up to F3,
`muse-ember-1.1` effort max from F4 on); the orchestrator gated every merge. Gate on the merged tree:
fmt, build, clippy `-D warnings`, 537 tests, offscreen smokes (Main, ChatListPage, ChatPage,
EmptyChatPage, ReadyPage) with zero QML warnings.

### Fixed after live testing (F1–F4)
- Sending text works end to end; the composer field fills the row (measured by a test, not by reading
  the source).
- Opening a chat marks it read; reads from the phone clear the badge; history sync no longer restores
  old unread counts. The sidebar badge counts unread chats.
- Kaidan-style header background; "More" drawn once; icon-only rail below about 1080 px.
- Contact details open in a closable dialog; the star button is the Favorites filter; "+" opens a
  New chat dialog; avatars keep their size.
- App name "Plasmazap" everywhere; window icon from the bundled SVG; `scripts/dev-install-desktop.sh`
  installs the launcher and icon for the dev build.
- Faster chat opening: one cached database connection, one load per open, batched queries, indexes.

### Wave 4 — features
- Status (view, post, delete), channels (follow, read), contacts search, own profile edit, security
  code, privacy settings and blocklist, labels and quick replies, scheduled messages (local only: the
  app must be running), business profile display, bots list, settings sync.

### Final review fixes (F5)
- Media: sending attachments and downloading received documents, voice and video now work.
- History import acknowledges only what was stored; cleared and deleted chats stay deleted;
  disappearing messages expire; view-once can be opened once.
- Phone numbers and chat identifiers removed from logs.
- A lost keyring key stops with an error instead of silently creating a new key.
- Failed sends can be retried; database busy timeout and checked writes.
- Forward, poll voting, group admin, label editor, and the Channels, Scheduled and Blocklist pages are
  reachable from the UI; dead buttons wired.
- Less work on the GUI thread (coalesced updates, scoped receipt refresh).

### Not verified against the live service
Offline only (unit tests, fake links, offscreen smokes): media send/receive, status posting,
channels, privacy changes, blocking, labels sync, group admin, scheduled sending, retry. Verified
live by the user: sending text, read state, composer.
Remaining minors: `docs/reviews/2026-12-08-finish-app-backlog.md` ("Final review (MVP)").

## Epic 1 — "Usable daily client" (2026-12-08)

Run `2026-12-08-finish-app`, waves 1–3, executed by Muse agents (muse-spark-1.3-contributor), orchestrated
and gated by Claude. Plan: `docs/superpowers/plans/2026-12-08-finish-app.md`. Gate on the merged tree:
build, clippy `-D warnings`, 296 tests, offscreen smokes (Main, ChatListPage, ChatPage, ReadyPage) with
zero QML warnings.

### Shell and look (Kaidan look, NeoChat rail)
- Sidebar in the NeoChat style: Chats, Updates, Communities, Calls, Media and a "More" expander
  (Locked, Archived, Starred), stacked from the top; icon-only with tooltips in narrow windows; profile
  avatar and name in the footer.
- Chat list header ported from Kaidan's RosterPage: menu, rounded search, filter and favourite
  buttons; All/Unread/Favorites/Groups filters moved into the filter menu.
- Resizable chat-list column (width remembered); Esc closes the open conversation in every width.
- Kaidan conversation: header with avatar, call, video and search; bubbles with a real tail; date
  pills; composer with emoji left and attach and mic/send right.
- Jump-to-latest button with unread counter; Breeze overlay scrollbars.
- New borderless app icon (default and light variants).

### Chat list
- One-line previews elided at the edge; short dates (time, Yesterday, weekday, short date).
- Sent/delivered/read ticks instead of the queued-mail glyph.
- Profile pictures for contacts, groups and self, cached on disk.
- Real names: LID chats resolved to phone numbers; contact names from app-state sync, push names and
  verified business names.

### Conversations and messages
- Conversations open at the newest message; fixed a crash in the row click handler that kept chats
  from opening.
- Media: thumbnails and images download automatically, other files on demand, with an encrypted
  cache, reupload on expiry and progress; image, video, audio, file and sticker bubbles; viewer;
  attach, drag and drop, paste.
- Rich messages: polls (vote and tally), events, location, contact cards, view-once, disappearing
  timers.

### Chats and groups
- Chat actions in both directions: archive, pin, mute, lock, mark read/unread, delete, clear.
- Groups: metadata and participants stored, system messages (join, leave, subject), info page, create,
  roles, invite link, settings, leave.

### System
- Notifications with reply, tray unread badge, every sidebar entry routes to a page.

### Not in this epic
- Message operations (edit, delete for everyone, reactions, reply, forward, star): built, being
  integrated with the rich-message changes; lands in the next update.
- Status, channels, contacts and profile pages, privacy and blocking, labels, scheduled messages,
  business features (wave 4); audio and video calls, screen share, packaging (wave 5).
- Backlog: `docs/reviews/2026-12-08-finish-app-backlog.md`.

### Not verified against the live service
Verified offline (unit tests, mock links, offscreen smokes) and by screenshots of the live list.
Not yet checked live: media send/receive, chat actions syncing to the phone, polls/events, group
administration, notifications reply.
