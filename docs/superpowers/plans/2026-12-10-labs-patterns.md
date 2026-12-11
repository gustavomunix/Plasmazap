# Labs patterns — implementation plan

Spec: `docs/labs/analise-padroes-clientes-whatsapp.md` (consenso §2, inventário §4, gaps §6).
Decisions: casca 3 colunas → `Main.qml`/`ReadyPage.qml`/`NavRail.qml`; timeline → `MessageModel`
(`PAGE_SIZE 20`, `compute_breaks`); composer Kaidan (`Composer.qml`); wrappers (whatsie/thatsapp/whatRust)
não são referência de UI — só de casca (tray/notif/lock/settings/proxy/updater).

Lots (partitioned by file): l1-shell = Tasks 1-4 (arquivos disjuntos); l2-list = Tasks 5-6
(`ChatListPage.qml` then `chat_list_model.rs`, sequência); l3-chat = Tasks 7-10
(`ChatPage.qml`, `MessageDelegate.qml`, `Composer.qml`, `message_model.rs`, sequência);
l4-media = Tasks 11-12 (`MediaViewer.qml` then `media.rs`, sequência);
l5-final = Tasks 13-16 (updates/channels/calls/settings, arquivos disjuntos entre si).

## Global Constraints

- Work inside `nix develop`. Gate before reporting: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, and
  `QT_QPA_PLATFORM=offscreen timeout 15 ./target/debug/whatsapp-plasma --smoke`
  with zero QML warnings on stderr.
- No hardcoded colours/styling in QML: `Kirigami.Theme` / `Kirigami.Units` only.
  User-visible strings through `i18n()`/`i18nc()`.
- Conventional commits (`feat(...)`, `fix(...)`, `test(...)`), one logical change per commit.
- Do only your task. Never `git stash`. Never edit `../labs/`.
- Before Rust/cxx-qt/QML/Kirigami work read `.agents/skills/kde-plasma-rust/SKILL.md`
  and the reference it points to.

## Onda 1 (executável de imediato — arquivos disjuntos, cada uma com teste)

### Task 1: Busca da lista via model filter (l1-shell)

**Files:** `src/qml/chats/ChatListPage.qml` (only) + new `tests/tst_ChatListSearch.qml`.

**Change:** ligar `searchText` ao filtro do model (`requestChatFilter`/`setLabelFilter` ou role de busca
do `ChatListModel`) em vez de filtrar delegados localmente; `Esc` limpa a busca; strings via `i18n()`.
Não tocar no bridge nesta task.

**Test (RED first):** `tst_ChatListSearch.qml` com model stub: digitar "ana" mostra só Ana; limpar restaura a lista.

**Commit:** `test(qml): ChatListPage search filters via model`, `feat(qml): model-backed chat list search`.

### Task 2: Ordenação pin primeiro + filtro no ChatListModel (l1-shell)

**Files:** `src/bridge/chat_list_model.rs` (only) + unit tests no mesmo ficheiro.

**Change:** garantir ordenação pin primeiro (depois atividade) e `requestChatFilter` cobrindo
All/Unread/Favorites/Groups/Archived + texto de busca; sem mudar QML.

**Test:** `chat_list_pins_first`, `chat_list_filter_unread_and_search` (seed em temp DB ou rows em memória).

**Commit:** `feat(timeline): pin-first ordering and search filter in ChatListModel`.

### Task 3: NavRail com badge e labels i18n (l1-shell)

**Files:** `src/qml/nav/NavRail.qml` (only) + registo em teste offscreen existente.

**Change:** `RailEntry` com `accessibleName`/`i18n()` em todas as secções, `MessageCounter` badge de
não-lidas, modo `labelled`/`icon-only` por largura; só `Kirigami.Theme`/`Units`.

**Test:** smoke offscreen carrega `NavRail` sem warnings; assert de badge > 0 visível com stub.

**Commit:** `feat(qml): NavRail unread badge and i18n labels`.

### Task 4: PairCodePage com estados de erro i18n (l1-shell)

**Files:** `src/qml/onboarding/PairCodePage.qml` (only) + smoke `--smoke-page=pair-code`.

**Change:** estados vazio/enviando/código-expirado/erro via `AppController.pairCode`/`qrExhausted`,
botão copiar código, todas as strings `i18n()`; sem hardcoded colors.

**Test:** `--smoke-page=pair-code` contra `tests/fixtures/app.db` sai 0 sem warnings; teste QML
assert estado de erro renderiza mensagem.

**Commit:** `feat(qml): PairCodePage error and expiry states`.

## Onda 2 — Casca/navegação + lista (l2-list)

### Task 5: ReadyPage openChat por secção (l2-list)

**Files:** `src/qml/ReadyPage.qml` (+ teste QML).

**Change:** `selectSection`/`openChat`/`closeChat`/`adaptToWidth` cobrindo chats/locked/archived/updates/
channels/communities/calls/media/scheduled; `Esc`/`Alt+Left` fecha conversa.

**Test:** `tst_ReadySections.qml`: abrir cada secção, voltar, `Esc` fecha.

**Commit:** `feat(qml): ReadyPage section routing`.

### Task 6: ChatDelegate completo (l2-list)

**Files:** `src/qml/chats/ChatDelegate.qml`, `src/qml/chats/ChatTime.js` (+ teste).

**Change:** avatar/ticks/preview (`You:`/sender)/pin/mute/unread pill 99+/label chips/locked overlay;
buckets Hoje/Ontem/dia; `isPhoneLike` sem iniciais de telefone.

**Test:** `tst_ChatDelegate.qml`: pill 99+, pin, mute, locked overlay.

**Commit:** `feat(qml): ChatDelegate states and relative time`.

## Onda 3 — Chat/composer (l3-chat, em sequência: ChatPage → MessageDelegate → Composer → message_model)

### Task 7: ChatPage timeline paginada (l3-chat)

**Files:** `src/qml/chat/ChatPage.qml` (+ teste).

**Change:** header avatar+presence, timeline `BottomToTop`, `dayLabel`/`groupBegin`, jump-to-latest,
forward picker, locked gate; posicionar em `onChatLoaded`.

**Test:** `tst_ChatPage.qml`: abre chat B, `chatLoaded`, timeline no fim.

**Commit:** `feat(qml): ChatPage paginated timeline`.

### Task 8: MessageDelegate ramos ricos (l3-chat)

**Files:** `src/qml/chat/MessageDelegate.qml`, `src/qml/elements/MessageBackground.qml` (+ teste).

**Change:** tail sender-side, quoted strip, ticks, reactions pill, retry/starred/edited;
ramos Poll/Event/Location/Contact/Order/ViewOnce + `MessageContextMenu` Reply/Copy/React6/Forward/Star/Edit/Delete.

**Test:** `tst_MessageDelegate.qml`: cada ramo renderiza; menu tem 7 ações.

**Commit:** `feat(qml): MessageDelegate rich branches`.

### Task 9: Composer funcional (l3-chat)

**Files:** `src/qml/chat/Composer.qml` (+ teste).

**Change:** reply/edit strip, `Enter` envia / `Shift+Enter` newline, attach grid file/photos + `DropArea`,
schedule dialog, quick-replies `/`; emoji/voz seguem desabilitados com tooltip M-I18 (não implementar picker aqui).

**Test:** `tst_Composer.qml`: Enter envia, strip reply aparece, attach abre dialog.

**Commit:** `feat(qml): Composer send/reply/attach/schedule`.

### Task 10: Fio de envio poll-vote/event-RSVP (l3-chat)

**Files:** `src/bridge/message_model.rs` (+ testes Rust).

**Change:** habilitar `pollVoteRequested`/`eventRespondRequested` → `Command` → backend; sem mudar QML.

**Test:** `poll_vote_sends_command`, `event_rsvp_sends_command`.

**Commit:** `feat(timeline): poll vote and event RSVP send path`.

## Onda 4 — Mídia (l4-media, em sequência)

### Task 11: MediaViewer + conteúdos (l4-media)

**Files:** `src/qml/chat/MediaViewer.qml`, `src/qml/chat/media/*`, `src/qml/chat/content/*` (+ teste).

**Change:** viewer fullscreen Esc-fecha + caption; ramos Image/Video/Audio/File/Sticker/Location/ContactCard.

**Test:** `tst_MediaViewer.qml`: abre imagem e vídeo com caption.

**Commit:** `feat(qml): MediaViewer and media branches`.

### Task 12: Backend media upload/download (l4-media)

**Files:** `src/backend/media.rs` (+ testes Rust).

**Change:** `downloadMedia`/`UploadMedia` com progresso e caps; sem mudar QML.

**Test:** download/upload contra fixture temp, progresso monotónico.

**Commit:** `feat(backend): media transfer with progress`.

## Onda 5 — Status/canais/chamadas/config (l5-final)

### Task 13: Updates + StoryViewer + StatusComposer (l5-final)

**Files:** `src/qml/updates/UpdatesPage.qml`, `src/qml/updates/StoryViewer.qml`,
`src/qml/updates/StatusComposer.qml` (+ teste).

**Test:** smoke `--smoke-page=updates` + `tst_StoryViewer.qml` (segmentos + `markSeen`).

**Commit:** `feat(qml): status view and composer`.

### Task 14: ChannelsPage + ChannelDialog (l5-final)

**Files:** `src/qml/updates/ChannelsPage.qml`, `src/qml/updates/ChannelDialog.qml` (+ teste).

**Test:** smoke `--smoke-page=channels` + follow-by-ID via stub.

**Commit:** `feat(qml): channels follow and create`.

### Task 15: CallsPage fase P6 (l5-final)

**Files:** `src/qml/calls/CallsPage.qml`, `src/qml/system/Notifier.qml` (+ teste).

**Change:** manter placeholder + prompt Accept/Decline UI-only; documentar `calls-plan` caminho B
como próximo passo (sem WebEngine nesta task).

**Test:** smoke `--smoke-page=calls` sem warnings.

**Commit:** `feat(qml): calls placeholder with incoming-call prompt`.

### Task 16: Settings hub completo (l5-final)

**Files:** `src/qml/settings/SettingsPage.qml`, `src/qml/settings/PrivacyPage.qml`,
`src/qml/settings/BlocklistPage.qml` (+ teste).

**Change:** FormCard hub General/Account/Notifications/Privacy/Storage/About; `PrivacyCombo`
sync em `settingsChanged`; `unblock` com confirmação; tudo `i18n()`.

**Test:** smoke `--smoke-page=settings` + toggle privacy persiste no stub.

**Commit:** `feat(qml): settings hub with privacy and blocklist`.
