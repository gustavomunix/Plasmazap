# Whatsnative features — plano para paridade completa no Plasmazap

Spec: `docs/labs/analise-whatsnative-completa.md` (arquitetura, padrões
por tela, matriz §4, oficial-only §5, conflitos §6, evidência §7).
Objetivo: **todas** as features do whatsnative (WN) no nosso cliente,
mais os itens oficial-only que a API da crate pinada sustentar,
sem regredir vantagens nossas (SQLCipher+oo7 por conta, cache de mídia
cifrado, envio otimista persistido, labels, scheduled, reply inline).

## Global Constraints (obrigatório em todas as tasks)

- Trabalhar dentro de `nix develop` (em `source-code/`). Gate antes de
  reportar cada task, com output fresco:
  `cargo fmt --check` · `cargo clippy --all-targets -- -D warnings` ·
  `cargo test --locked` · smoke offscreen
  `QT_QPA_PLATFORM=offscreen timeout 15 ./target/debug/whatsapp-plasma --smoke`
  com zero QML warnings/errors no stderr (log `SMOKE: window shown`).
  Páginas novas: também `--smoke-page=<name>` contra
  `tests/fixtures/app.db`.
- QML: sem cores/estilos hardcoded — só `Kirigami.Theme` /
  `Kirigami.Units`. Toda string visível via `i18n()`/`i18nc()`
  (catálogo pt_BR é a Task 54; strings novas já nascem marcadas).
- Commits atómicos: um logical change por commit, Conventional
  (`feat(scope):`, `fix(scope):`, `test(scope):`, `docs(scope):`).
  Nunca `git stash`; nunca editar `../labs/`.
- Antes de Rust/cxx-qt/QML/Kirigami: ler
  `.agents/skills/kde-plasma-rust/SKILL.md` e a referência apontada.
- Teste RED primeiro quando a task tiver teste novo (unit/qmltest);
  claim de "presente" exige probe, não leitura (a análise é só leitura).
- Spikes (W0) são bloqueantes: task que depende de API não provada na
  crate pinada `whatsapp-rust v0.8.0` só começa após o spike fechar.

## Regra de ondas (partição por ficheiro)

Mesmo ficheiro = mesma onda, em sequência dentro da onda. Ondas com
ficheiros disjuntos podem correr em paralelo; ondas que partilham
ficheiro **nunca** em paralelo. Ordem global = dependência primeiro,
impacto/esforço depois dentro de cada onda. `ReadyPage.qml` tem dono
único (W10) — nenhuma outra onda o toca.

| onda | ficheiro(s) dono | depende de |
|---|---|---|
| W0 decisões+spikes | `docs/superpowers/specs/*spike*`, ADRs | — |
| W1 store | `src/store/{schema,migrations,messages,chats,status,media,calls,business}.rs` | W0-T02 (ordem V7) |
| W2 intake | `src/backend/translate.rs`, `src/backend/history.rs` | W1 |
| W3 protocolo interno | `src/backend/{messages,actor,session}.rs` | W0-T01/T02, W1, W2 |
| W4 envio/transporte | `src/backend/{send,message_ops,media}.rs` | W2, W3 |
| W5 domínio estruturado | `src/backend/{structured,privacy,groups,contacts}.rs` | W2, W3 |
| W6 backends novos | `src/backend/{calls,record}.rs` (novos) | W0-T02/T03, W3 |
| W7 bridge app | `src/bridge/app_controller.rs` | W3 |
| W8 bridge listas | `src/bridge/{chat_list_model,contact_model,privacy_model}.rs` | W1, W5 |
| W9 bridge conversa | `src/bridge/{message_model,status_model,notifier,calls_model}.rs` | W2–W6 |
| W10 shell | `src/qml/{Main,ReadyPage}.qml`, `src/qml/nav/NavRail.qml` | W7, W8 |
| W11 lista QML | `src/qml/chats/*` | W8, W10 |
| W12 conversa QML | `src/qml/chat/ChatPage.qml` | W9, W10 |
| W13 bolhas QML | `src/qml/chat/MessageDelegate.qml`, `src/qml/chat/content/*`, `src/qml/chat/media/*` | W12 |
| W14 composer QML | `src/qml/chat/Composer.qml` | W12 |
| W15 viewer QML | `src/qml/chat/MediaViewer.qml` | W13 |
| W16 telas restantes | `src/qml/{updates,onboarding,settings,info,groups,starred,media,calls}/*` | W9–W15 |
| W17 busca+chamadas UI | overlay novo `src/qml/search/*`, `src/qml/calls/*` | W1 (FTS), W6, W9 |
| W18 transversal | `po/*`, `CMakeLists.txt`, `tests/*`, `.github/workflows/ci.yml` | todas (harness T55/W0+) |

## W0 — Decisões e spikes (sem código de feature)

### Task 1: ADR monolito-vs-daemon + multi-conta 1-viva-vs-N-vivas
**Files:** `docs/superpowers/specs/2026-12-10-adr-monolito-multi-conta.md` (novo).
**Referencia:** labs/whatsnative/crates/daemon/src/account/lifecycle.rs:130 — create_account
**Change:** registar as 3 decisões: (a) monolito aceito (cancelar
framing/handshake/multi-cliente/`device_id`; guardar versão/snapshot
interno + shutdown por sinal); (b) multi-conta 1-viva sequencial
(recomendado: compatível com `InstanceLock`/1 link/`active_db`) vs
N-vivas (refactor com journal successor); (c) contrato LoggedOut
(reter histórico ≠ wipe voluntário) + reescrita dos testes destrutivos
como contrato novo. Sem ADR, W3/W8 não começam.
**Test:** doc revista; lista de testes a reescrever nomeada.
**Commit:** `docs(adr): record monolith, single-active-account and logout-retain contracts`.

### Task 2: Spike API da crate pinada (voip, groups, privacy, status, wrappers)
**Files:** `docs/superpowers/specs/2026-12-10-spike-crate-api.md` (novo; só leitura da crate em `~/.cargo/git/checkouts` do `nix develop`).
**Referencia:** labs/whatsapp-rust/src/client/voip.rs:408 — pub fn voip
**Change:** provar por assinatura: voip place/accept/video-plane/
screen-share; `Groups::set_ephemeral`, approval/add-mode outgoing,
foto de grupo; valores de `PrivacyCategory` (`messages`, `calladd`,
`blacklist`, About-vs-Status 2ª categoria?); send contact/product/
order/payment; status receipts/reação; desembrulho ephemeral/viewOnce
pela lib; poll `vote_raw`, events `respond_raw`; `FavoriteStickerUpdate`;
forward-mídia relay; pin de mensagem. Saída: tabela existe/não-existe +
versão/bump necessário por item da matriz.
**Test:** cada "existe" com `file:line` da crate; cada "não existe" com
a query usada. Tasks dependentes bloqueadas até fechar.
**Commit:** `docs(spike): pin whatsapp-rust v0.8 facade surface`.

### Task 3: Spike gravação de áudio/vídeo (QtMultimedia vs cpal+opus)
**Files:** `docs/superpowers/specs/2026-12-10-spike-record-stack.md` (novo).
**Referencia:** labs/whatsnative/crates/audio/src/recorder.rs:7 — TARGET_SAMPLE_RATE
**Change:** o `flake.nix` já traz `qt6.qtmultimedia`+`pkgs.libopus`.
Decidir a stack: `QMediaRecorder`/`QAudioInput`/`QCamera` (Qt) vs
cpal+libopus (padrão WN). Mesma decisão serve PTV (câmera). Critérios:
16kHz mono OGG/Opus <16KB/s, waveform64, dispositivos removíveis,
permissões Plasma, sem travar UI thread.
**Test:** protótipo descartável fora da árvore (ou `examples/`) que
grave 3s e prove formato+waveform; resultado no doc.
**Commit:** `docs(spike): choose QtMultimedia vs cpal+opus for PTT/PTV`.

### Task 4: Spike progresso real de mídia (chunk vs spinner)
**Files:** `docs/superpowers/specs/2026-12-10-spike-media-progress.md` (novo).
**Referencia:** labs/whatsnative/crates/gui/src/components/message_bubble/media.rs:358 — Indeterminate
**Change:** provar se session/download/upload da crate expõe progresso
por chunk ou só whole-buffer. Se não expõe: decisão honesta = UI
indeterminada (padrão WN) até haver chunk; proibir % falso `0→100`.
Inclui cancelamento (transporte suporta abort?).
**Test:** leitura do trait `LinkDriver`/session com `file:line`.
**Commit:** `docs(spike): media progress reality check (chunk vs spinner)`.

## W1 — Store (dono único `src/store/*`, sequencial)

### Task 5: Migração V7a — receipts por estado `MIN(ts)`
**Files:** `src/store/schema.rs`, `src/store/migrations.rs`, `src/store/messages.rs` (só `set_receipt`).
**Referencia:** labs/whatsnative/crates/chat-store/src/schema.rs:96 — message_receipts
**Change:** tabela receipts passa a ter `receipt_type` na PK
(`sent/delivered/read/played`); `set_receipt` grava `MIN(ts)` por
(participante,estado) em vez de overwrite que perde `delivered`.
Migração v6→v7 a partir dos dados atuais sem perder linhas.
**Test:** unit: delivered@10+read@20 = 2 linhas; replay@5 corrige sem
duplicar; upgrade v6→v7 preserva mensagens.
**Commit:** `feat(store): per-type receipts with MIN(ts) (V7a)`.

### Task 6: Migração V7b — retenções duráveis (offline receipts, played pending)
**Files:** `src/store/schema.rs`, `src/store/migrations.rs`, `src/store/messages.rs` (novas tabelas + pruning).
**Referencia:** labs/whatsnative/crates/chat-store/src/schema.rs:190 — offline_receipts
**Change:** `offline_receipts` (cap 4096/7d, padrão WN) p/ receipt
antes da linha existir; `audio_played_pending` (mesmo padrão); aplicar
no insert outgoing/incoming. Depende da ordem V7 (Task 5 primeiro).
**Test:** receipt-antes-linha aplica no insert; órfão poda aos 7d/cap;
replay de history continua 0 inserções duplicadas.
**Commit:** `feat(store): durable offline receipts and played-pending queues (V7b)`.

### Task 7: Read-state watermark+ids e seen-flags anti-snapshot
**Files:** `src/store/chats.rs`, `src/store/messages.rs` (`touch_chat`), `src/store/migrations.rs` (se faltar coluna).
**Referencia:** labs/whatsnative/crates/chat-store/src/queries.rs:214 — read_boundary_ms
**Change:** substituir heurística `count(ts>read_ts)` por watermark
`(read_boundary_ts, extra_ids cap)`; upserts de chats ganham seen-flags
para hidratação nunca sobrescrever mute/archive/read live (padrão
`overwrite:false` do WN). Desbloqueia badge (Task 28) e notificação
já-lida (Task 33).
**Test:** dois irmãos mesmo-ts; replay antigo não ressuscita unread;
mute live sobrevive a chunk antigo de histórico.
**Commit:** `feat(store): watermark read-state with seen-flags`.

### Task 8: FTS sanitizado + `arrival_id` + `synchronous=FULL`
**Files:** `src/store/messages.rs` (`search_messages:737`), `src/store/schema.rs`, `src/store/mod.rs` (open pragmas).
**Referencia:** labs/whatsnative/crates/chat-store/src/fts.rs:93 — build_match_query
**Change:** portar `build_match_query` do WN (prefixo por termo,
neutralizar `AND/OR/NOT`/aspas/parênteses, `<3` chars → fallback
recency) antes do `MATCH` verbatim atual; coluna `arrival_id`
persistido para paginação estável; `PRAGMA synchronous=FULL` +
checkpoint. FTS rebuild só com id estável (depois da coluna).
**Test:** queries `"`, `-`, `NOT`, `(`, `noon` casa `noonday` sem erro;
ordem de chegada após VACUUM simulado; pragma==2.
**Commit:** `fix(store): sanitized FTS query, arrival ids, FULL synchronous`.

### Task 9: Store de listas — Pinned/Marked/draft/status/calls/business
**Files:** `src/store/chats.rs`, `src/store/status.rs`, `src/store/calls.rs`, `src/store/business.rs`, `src/store/media.rs`.
**Referencia:** labs/whatsnative/crates/chat-store/src/queries.rs:2459 — pinned_messages
**Change:** (i) predicado base `archived=0` p/ All/Unread/Favorites/
Groups/label (a **bug** da análise §4.1 — camada store); (ii)
`pinned_ts` de **mensagem** (coluna + teto 30d na escrita); (iii) flag
`unread_marked` separada (parar `unread=max(.,1)`); (iv) `chats.draft`
já existe — garantir leitura/escrita atómica aqui (UI na Task 44);
(v) status: `mark_seen` por ids de segmento (não por remetente);
(vi) calls: schema de histórico (All/Missed, duração, kind conversa);
(vii) business: preservar coleções agrupadas (não achatar) + dedup sha
de mídia; (viii) mídia: query por chat+kind p/ galerias (Task 52).
**Test:** unidade por item (archived só em Archived; marked com
unread 0; seen 1-de-3 segmentos; collections round-trip 2 coleções).
**Commit:** `feat(store): pinned/marked/draft/status-seen/calls/business primitives`.

## W2 — Intake backend (dono `translate.rs`+`history.rs`, sequencial)

### Task 10: Struct typing/presence única com TTL
**Files:** `src/backend/translate.rs` (presença/typing), `src/backend/messages.rs` (só tipos `TypingState`/`Presence` se já não vivem aqui — mover para cá se preciso).
**Referencia:** labs/whatsnative/crates/core/src/presence.rs:219 — PresenceRegistry
**Change:** `TypingState{chat,sender,name,kind:Text|Audio,expires}` +
TTL 10s renovável, limpa na mensagem do sender; parar de achatar
`RecordingAudio` em typing; `PresenceChanged` ganha
`last_seen: Option<i64>`. Consumidores: Tasks 37/40/41/43/44 — definir o
shape aqui uma vez.
**Test:** fake-now avança 11s sem `paused` → sumiu; Recording≠Typing;
evento preserva `last_seen`.
**Commit:** `feat(backend): unified typing/presence state with TTL`.

### Task 11: Desembrulhar ephemeral/viewOnce + fonte do timer
**Files:** `src/backend/translate.rs`, `src/backend/history.rs`.
**Referencia:** labs/whatsnative/crates/chat-store/src/materialize.rs:145 — ephemeral_message
**Change:** desembrulhar `ephemeralMessage`/`viewOnce` v1/v2/v2ext
(portar materialize do WN) **ou** provar no spike T02 que a lib já
desembrulha (então só mapear); aplicar `A::Ephemeral` em
`group_update_parts` e no histórico → `chats.ephemeral_secs` (hoje
descartado, por isso sweep/tick estão inertes). Sem esta fonte, não
ligar sweep nem UI de timer (Task 54).
**Test:** espelho de `classifies_ephemeral_wrapped_text` (WN); Ephemeral
604800/0 grava timer; `expires_at` calculado pelo caminho real.
**Commit:** `feat(backend): unwrap ephemeral/view-once and populate chat timer`.

### Task 12: Metadados de voz/PTV/GIF no intake
**Files:** `src/backend/translate.rs` (só ramos de mídia/áudio).
**Referencia:** labs/whatsnative/crates/chat-store/src/materialize.rs:644 — ptt_and_audio_are_distinct
**Change:** `aud.ptt/seconds/waveform` → `MessageContent`/store media
(colunas já existem); distinguir VoiceNote de áudio-arquivo;
classificar `ptv_message` recebida como kind próprio (receber ≠
gravar, análise §6.8); `VideoMessage.gifPlayback` → flag `isAnimated`.
**Test:** fixture ptt+waveform64 round-trip; fixture `ptv_message` →
kind ptv; fixture GIF → `isAnimated=true`.
**Commit:** `feat(backend): persist voice metadata, PTV and GIF flags on intake`.

### Task 13: Flags de domínio no intake — menção, played, receipts/status
**Files:** `src/backend/translate.rs`, `src/backend/history.rs`.
**Referencia:** labs/whatsnative/crates/core/src/mentions.rs:29 — format_mentions
**Change:** origem única da flag `is_mention` em `ReceivedMessage`
(menção ao próprio JID/LID, incluindo caption/quote quando o spike
T02 mostrar os campos); aplicar receipts via store V7 (Task 5/6,
incl. `played` recebido que hoje é no-op); seen-flags no seed de
histórico (Task 7). Guarda view-once preparada p/ o emissor (Task 19).
**Test:** mensagem com menção → `is_mention=true` também em
muted/arquivado; receipt antes da linha aplica (Task 6); histórico
antigo não ressuscita chat lido.
**Commit:** `feat(backend): mention flag and receipt application on intake`.

### Task 14: Tipos especiais display-only no intake
**Files:** `src/backend/translate.rs` (só projeção; parser vCard na Task 27/W5).
**Referencia:** labs/whatsnative/crates/chat-store/src/business.rs:49 — hydrated_template
**Change:** classificar sem cair em Unsupported: template/buttons/
list/interactive/nativeflow/carousel (projeção display-only, botões
disabled, sem ids/tokens no blob), produto recebido (card preço/img),
live-location (kind próprio + updates pin in-place), `sticker_pack`,
`group_invite`, `album`, pagamento (kind informativo, **nenhum**
comando de transferência). Order/location existentes ficam como estão.
**Test:** fixtures hydrated/nativeflow/list → kinds certos e blob sem
token; live-location update substitui in-place; payment sem comando.
**Commit:** `feat(backend): display-only projections for business/special kinds`.

## W3 — Protocolo interno (dono `messages.rs`+`actor.rs`+`session.rs`, sequencial)

### Task 15: LoggedOut não-destrutivo + estado próprio
**Files:** `src/backend/messages.rs`, `src/backend/translate.rs` (só carregar reason/message), `src/backend/actor.rs:1416,2505`.
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/completion.rs:14 — UiEvent::LoggedOut
**Change:** `DomainEvent::LoggedOut{reason,message}` deixa de fazer
`wipe_active`; grava `logout_message` persistido, marca conta
unpaired/**retida**; dir+chave só apagam no logout voluntário
confirmado (Task 29). Estado `logged_out` separado no reducer (não
fundir com `NeedsOnboarding`), preservando a message p/ a tela.
Pré-requisito do ADR T01; reescrever testes destrutivos como contrato.
**Test:** injetar LoggedOut (estender padrão de `actor.rs:4548`) →
`app.db` continua, entry retida; logout explícito apaga só essa conta.
**Commit:** `fix(backend): retain history on server logout, wipe only on explicit logout`.

### Task 16: Chave órfã + Retry honesto no pareamento
**Files:** `src/backend/actor.rs:1389-1394`, `src/backend/actor.rs:423`.
**Referencia:** labs/whatsnative/crates/daemon/src/account/lifecycle.rs:148 — remove_account
**Change:** cleanup de falha em `prepare` chama `keys.delete(&id)`
após `remove_account` (hoje segredo vaza para sempre); `Command::Retry`
reinicia `StartPairing` com o mesmo `PairMode` se o link morreu (hoje
noop se `link_rx.is_some()`).
**Test:** falha de keystore → `MemoryStore.get(id)==None`; falha de
link no pairing → Retry emite `StartPairing` 1×.
**Commit:** `fix(backend): delete orphaned account key; honest pairing retry`.

### Task 17: Disconnected visível + Syncing distinto + deadlines absolutos
**Files:** `src/backend/messages.rs`, `src/backend/translate.rs`, `src/backend/actor.rs`, `src/backend/session.rs`.
**Referencia:** labs/whatsnative/crates/daemon/src/session_bridge/translate.rs:302 — Syncing
**Change:** `Disconnected{reason}` deixa de ser ignorado (hoje
`translate.rs:1227` descarta payload); evento `Syncing` entre Paired
e HistorySynced (composer bloqueado); deadlines absolutos
`expires_at_ms`/`issued_at` parede p/ QR e código (substituir
relativos `timeout_secs` que mentem em replay); Hub subscribe com
replay do último estado de conexão (snapshot interno barato, sem
daemon — ADR T01).
**Test:** reduce `Disconnected!=ready` com erro=reason; sequência não
libera composer cedo; sink tardio recebe `Connected`; evento
reentregue 30s depois tem `remaining=timeout-30`.
**Commit:** `feat(backend): visible disconnect, syncing state, absolute pairing deadlines`.

### Task 18: ReconnectSession manual + erro retryable + canal bounded
**Files:** `src/backend/session.rs` (WaLink pause/resume),
`src/backend/messages.rs` (Command/erro), `src/backend/actor.rs`.
**Referencia:** labs/whatsnative/crates/daemon/src/server/requests.rs:671 — ReconnectSession
**Change:** `Command::ReconnectSession` sem recriar sessão, com veto
pós-LoggedOut; `ErrorCode` ganha `retryable` (disco≠retryable,
rede=retryable); Hub/channel bounded 256 com erro visível em fila
cheia (hoje unbounded, `dropped_full` silencioso). Sem framing/
handshake (cancelado no ADR).
**Test:** FakeLink regista pause/resume 1×; veto pós-LoggedOut;
classificação disco/rede; fila cheia → erro, não drop.
**Commit:** `feat(backend): manual reconnect, retryable errors, bounded hub channel`.

### Task 19: Emissor de typing-out, played e menção (motor)
**Files:** `src/backend/messages.rs` (Commands), `src/backend/actor.rs`, `src/backend/session.rs`.
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/played.rs:45 — mark_audio_played
**Change:** `Command::SetTyping` (composing/paused 2,5s — backend já
pronto, falta caller na Task 48); `mark_as_played` ao tocar de fato
1× **excluindo elegibilidade view-once** (guarda WN `played.rs`,
decisão §6.9), persistindo `listened`+fila offline (Task 6); título/
payload de menção p/ notificação (Task 33) consumindo a flag da Task 13.
**Test:** FakeLink: 1 composing + paused aos 2,5s; tocar 1× emite 1
receipt, re-tocar não duplica, offline fica pending; view-once de
áudio não emite.
**Commit:** `feat(backend): typing-out, played emitter and mention payload`.

## W4 — Envio e transporte (dono `send.rs`+`message_ops.rs`+`media.rs`, sequencial)

### Task 20: Caption real + quote completo + guards editar/apagar
**Files:** `src/backend/send.rs`, `src/backend/message_ops.rs`, `src/bridge/message_model.rs` (só o call site da caption).
**Referencia:** labs/whatsnative/crates/session/src/quoting.rs:57 — ContextInfo
**Change:** (i) caption do envio de mídia deixa de ser `String::new()`
(bug de 1 linha — backend já aceita); (ii) quote com
participant+preview/kind no wire grupo/mídia e snippet
sender+body; (iii) guardas `can_edit` (<15min, own, sent, texto) e
`can_delete_everyone` (janela) cliente+revalidação no backend;
forward de view-once recusado na origem (espelho WN).
**Test:** unit caption='praia'; FakeLink `ContextInfo` completo
grupo+mídia; fronteira 14:59/15:00; forward view-once → nenhum envio.
**Commit:** `fix(backend): real media caption, full quote, edit/delete guards`.

### Task 21: Enviar view-once + poster de vídeo + áudio com metadados
**Files:** `src/backend/send.rs`, `src/backend/media.rs` (`make_thumb`).
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/mutations.rs:839 — view_once
**Change:** flag `view_once` em Image/Video/Audio no proto +
`Command::SendMedia.view_once`; `jpeg_thumbnail` no envio de vídeo;
áudio envia `seconds/ptt/waveform` (dados da Task 12/31). Toggle na
prévia é QML (Task 44).
**Test:** proto com flag+roundtrip no translate; upload de fixture com
thumb `Some`; áudio ptt com waveform64 no wire.
**Commit:** `feat(backend): send view-once, video poster and voice metadata`.

### Task 22: Forward de mídia sem degradar + relay CDN
**Files:** `src/backend/send.rs`, `src/backend/message_ops.rs`, `src/backend/media.rs`.
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/mutations.rs:466 — forward_message
**Change:** remover a recusa "cannot forward media yet"; forward por
coordenadas CDN/proto (preserva kind/media_id, sem insert de texto
degradado). Depende do que o spike T02 provar na crate; se exigir bump
de lib, parar e reestimar (risco §6).
**Test:** image/document preservam kind+media_id no FakeLink.
**Commit:** `feat(backend): forward media by CDN coordinates without degradation`.

### Task 23: Progresso honesto + cancel + policy auto-download
**Files:** `src/backend/media.rs`, `src/backend/session.rs` (só trait de progresso).
**Referencia:** labs/whatsnative/crates/gui/src/components/message_bubble/media.rs:358 — Indeterminate
**Change:** conforme spike T04: progresso por chunk (`MediaProgress`
interior 25/50/75) **ou** spinner indeterminado honesto — nunca % falso;
cancel de download/upload se o transporte suportar; `should_auto_download`
lê setting por tipo/rede (UI na Task 47) mantendo default atual.
**Test:** FakeTransport emite 25/50/75 ou estado indeterminado; cancel
para a transferência; setting never/always respeitado.
**Commit:** `feat(backend): honest media progress, cancel and auto-download policy`.

### Task 24: Sweep pending órfão + status monotónico sem fake-success
**Files:** `src/backend/actor.rs` (startup), `src/backend/send.rs`.
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/mod.rs:3470 — mark_send_failed
**Change:** no startup, `pending-{req}` sem dono → `failed` retryável
(hoje retry exige failed e o pending é eterno pós-crash); fila de
status continua monotónica com Failed-sticky (antigressão só parcial
hoje). UI de retry já existe.
**Test:** semear pending pré-restart → arranca como failed → retry
envia body/quote guardados.
**Commit:** `fix(backend): sweep orphaned pending sends to retryable failed`.

## W5 — Domínio estruturado (dono `structured.rs`+`privacy.rs`+`groups.rs`+`contacts.rs`, sequencial)

### Task 25: Decifrar intake selado (poll/event) — puros já prontos
**Files:** `src/backend/structured.rs`, `src/backend/translate.rs` (só o call site do intake).
**Referencia:** labs/whatsapp-rust/src/features/polls.rs:249 — decrypt_vote
**Change:** ao receber PollVote/EventResponse, abrir com o
`message_secret` da criação → `options_hash`/`response` reais em vez
de `''`; gravar `myVote`/`myResponse` no `rich_data_json`. Hoje só o
total conta; hash errado contaria voto na opção errada sem erro.
**Test:** round-trip com ballot de terceiro conta na opção certa;
minha resposta fica `going` etc.
**Commit:** `feat(backend): open sealed poll/event ballots on intake`.

### Task 26: Comandos voto/RSVP + criar enquete/evento + localização
**Files:** `src/backend/structured.rs`, `src/backend/session.rs` (só wrappers `polls().vote_raw`/`events().respond_raw`/`send_location` provados no spike T02), `src/backend/send.rs` (só ramo location).
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/ops.rs:482 — send_location
**Change:** handlers p/ voto single+trocar voto e RSVP com
secret+creator da linha e rollback em falha; Commands de criar
enquete/evento reusando `validate_*` puros; estender `EventBlob`
(lat/lng/scheduled_call/extra_guests); `send_location` estática
espelhando o backend WN. Multi-choice **não** habilitar aqui.
**Test:** FakeLink captura voto+hash gravado; validação dupla não chama
o link; location emite `LocationMessage`.
**Commit:** `feat(backend): poll vote, event RSVP/create and send-location commands`.

### Task 27: vCard parser completo + múltiplos
**Files:** `src/backend/structured.rs` (só parser/serialização de contato).
**Referencia:** labs/whatsnative/crates/chat-store/src/contacts_text.rs:10 — shared_contacts_text
**Change:** portar `contacts_text` do WN (quoted-printable, folding,
N estruturado, `item1.TEL`, dedupe) mantendo o **card QML atual**;
blob passa a `vcards[]` com todos os cartões (hoje só o 1º + "+N more").
**Test:** casos do WN adaptados (QP, folding, múltiplos, dedupe).
**Commit:** `feat(backend): full vCard parser and multi-card support`.

### Task 28: Privacidade honesta — re-leitura pós-SET + estados unknown
**Files:** `src/backend/privacy.rs`, `src/backend/session.rs` (só fetch/set existentes).
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/privacy.rs:124 — set_privacy_category
**Change:** padrão WN: após SET, re-fetch e só gravar cache/emitir se
bater; estados `unknown`/`PrivacyCategoriesUnavailable` explícitos em
vez de combo −1 branco. Resolver `contact_blacklist`: conforme spike
T02, ou picker real (Task 38) ou **remover o valor dos combos e
rejeitar pré-IQ** (nunca enviar categoria que o servidor ignora).
`messages`/`calladd` só entram se os valores forem provados (T02).
**Test:** MockLink com read-back divergente → erro sem cache; zero IQ
p/ blacklist se removido; fetch falho → estado indisponível.
**Commit:** `fix(backend): privacy read-back verification and honest unknown states`.

### Task 29: Grupos — dados reais p/ a GUI (selfRole, invite, pending, parcial)
**Files:** `src/backend/groups.rs`, `src/backend/session.rs` (WaLink),
`src/backend/translate.rs` (só `Ephemeral` de grupo, já na Task 11).
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/groups.rs:384 — PendingApproval
**Change:** expor `selfRole`+announce/locked lidos do store
(`group_participants`); `invite_link(reset)` parametrizado (hoje
`false` hardcoded); propagar `JoinGroupResult::PendingApproval` até o
bridge como estado "aguardando aprovação" sem ativar chat; contar
sucessos por participante em mutações (erro/`add_request` se 0) e só
persistir aceitos; approval/add-mode outgoing e foto de grupo **só se
o spike T02 provar a API**.
**Test:** FakeGroups: reset muda o link; PendingApproval não ativa
chat; 1 ok+1 recusa → store só com aceito + erro parcial.
**Commit:** `feat(backend): real group roles, invite reset, pending joins, partial-failure accounting`.

### Task 30: Contatos/perfil — username, saved_name, refresh dedup
**Files:** `src/backend/contacts.rs`, `src/backend/profile.rs` (só validação de foto).
**Referencia:** labs/whatsnative/crates/chat-store/src/store/history_sync.rs:95 — username
**Change:** persistir `username` alheio (migration pequena no store,
fora da V7); `set_saved_name` editável preservando push/about;
refresh de about/avatar ao abrir info com dedup in-flight reusando os
pings existentes; corrigir validação da foto própria (FileDialog só
jpg/jpeg **ou** transcodificar no backend; erro desfaz o preview).
**Test:** enrich persiste username; round-trip saved_name LID/PN; PNG
rejeitado com erro visível (teste existente) + preview desfeito.
**Commit:** `feat(backend): contact username, editable saved name, deduped profile refresh`.

## W6 — Backends novos (dono `calls.rs`+`record.rs` novos; disjunto, mas sequencial)

### Task 31: Spike→fachada voip (`backend/calls.rs`)
**Files:** `src/backend/calls.rs` (novo), `src/backend/session.rs` (só wiring voip provado no T02).
**Referencia:** labs/whatsnative/crates/session/src/whatsapp/calls/registry.rs:289 — CallRegistry
**Change:** fachada sobre a API voip da crate: place/accept/decline/end
+ eventos tipados; registry como no WN (`session/calls/registry`).
Sem isto, nenhuma UI de chamadas (Tasks 40/57) começa. Incluir
video-plane só se o spike provar assinatura utilizável.
**Test:** FakeLink: place→Outgoing, offer→Incoming, accept→Active,
end liberta o registry.
**Commit:** `feat(backend): voip facade over pinned crate (place/accept/end + events)`.

### Task 32: State machine de chamadas + registro na conversa
**Files:** `src/backend/calls.rs`, `src/store/calls.rs` (schema da Task 9).
**Referencia:** labs/whatsnative/crates/core/src/calls.rs:251 — Admission
**Change:** portar a máquina do WN core/calls: roster por
`transaction_id` (ordena fora de ordem), Admission (2ª estaciona em
call-waiting, 3ª recusada), kind de conversa
Completed/Missed/Declined + badge de perdidas (dado novo). Screen-
share/add-participant ficam **disabled com tooltip** até spike de
captura (não fingir).
**Test:** unitários espelhando o WN (roster fora de ordem; decline da
waiting não derruba a ativa; insert→row→callback).
**Commit:** `feat(backend): call state machine, admission and conversation log kinds`.

### Task 33: Gravação PTT (`backend/record.rs`) — após spike T03
**Files:** `src/backend/record.rs` (novo), `src/backend/send.rs` (só consumir o ficheiro pronto).
**Referencia:** labs/whatsnative/crates/audio/src/recorder.rs:64 — PreparedNote
**Change:** captura→16k mono→waveform64→OGG/Opus com a stack decidida
no T03 (QtMultimedia ou cpal+opus); regras: <1s recusa, teto 600s,
cancelar descarta; presença `recording` via motor da Task 19. PTV
gravar/enviar é a Task 34, separada.
**Test:** unit do `prepare` (waveform64, duração, <1s recusa); fake
proto com `seconds/ptt/waveform` (Task 21).
**Commit:** `feat(backend): PTT recorder (16k Opus, waveform64, limits)`.

### Task 34: PTV gravar/enviar (`record.rs`, ramo câmera)
**Files:** `src/backend/record.rs`, `src/backend/send.rs` (ramo `ptv_message`).
**Referencia:** labs/whatsnative/crates/chat-store/src/materialize.rs:53 — ptv_message
**Change:** só após T03+T33: preview de câmera, encode mp4 curto,
envio como `ptv_message` (não vídeo comum). Receber já vem da Task 12.
**Test:** proto com `ptv_message` setado e vídeo não-setado.
**Commit:** `feat(backend): record and send PTV (ptv_message)`.

## W7 — Bridge app (dono `app_controller.rs`)

### Task 35: Controller — deadlines, sync, logged_out, offline honesto
**Files:** `src/bridge/app_controller.rs` (só este).
**Referencia:** labs/whatsnative/crates/core/src/app_state.rs:29 — issued_at
**Change:** propagar `timeout_secs`/`expires_at` do código e `issued_at`
do QR (hoje descartados; `PairCodePage` usa `qrExhausted` como proxy);
expor `sync_progress`; estado `logged_out` com message (Task 15) +
`can_send=false` offline; erro=reason do `Disconnected` (Task 17);
`ReconnectSession` invokable (Task 18); zoom de fonte persistido
(consumido na Task 49); logout voluntário invokable **só após** a
Task 15, com confirmação destrutiva na QML (Task 52).
**Test:** reduce `LoggedOut{message}` mantém message; deadline de 30s
reentregue calcula resto certo; offline: lista legível e envio falha
honesto sem pending.
**Commit:** `feat(bridge): absolute pairing deadlines, sync/logged-out states, reconnect`.

### Task 36: Controller — avisos identity-change/block-report visíveis
**Files:** `src/bridge/app_controller.rs` (só correlacionar erros/avisos).
**Referencia:** labs/whatsapp-rust/wacore/src/types/events.rs:914 — IdentityChange
**Change:** `on_identity_change` emite `SystemNotice` tocável abrindo o
security-code (fingerprint dedup já existe no backend); block/report
fire-and-forget passam a correlacionar erro visível (hoje silenciosos).
Única tarefa de avisos (não duplicar com contatos/settings).
**Test:** fingerprint novo = 1 notice, repetido = 0; tap abre o dialog
do JID certo; erro de block aparece.
**Commit:** `feat(bridge): visible identity-change and block/report feedback`.

## W8 — Bridge listas/perfil (dono `chat_list_model.rs`+`contact_model.rs`+`privacy_model.rs`, sequencial)

### Task 37: ChatListModel — filtros, roles, badges por destino
**Files:** `src/bridge/chat_list_model.rs` (só este).
**Referencia:** labs/whatsnative/crates/gui/src/app/chats.rs:22 — ChatFilter
**Change:** predicado `archived=0` nos dois lados (SQL+`matches_filters`)
no filtro All/Unread/Favorites/Groups/label; `ChatFilter::Pinned`
(`pinned_ts>0 AND archived=0`); tie-breaker `jid DESC`; roles novas:
`unreadMarked` (sentinel), `unreadMention`, `lastMessageStatus`,
`previewKind` (typing>draft>msg, consome Tasks 10/13), glyph+`Voice
0:14`+caption-vence, selo Channel, `(You)`/`#hash`; `unread_by_destination`
p/ badges do rail (Calls perdidas da Task 32); `selfRole`/announce/
locked de grupo (Task 29) p/ ligar o `isAdmin` da Task 54.
**Test:** archived+unread/fav/group só aparece em Archived; mark-unread
→ unread 0+marked+filtro inclui; mention>0 expõe role; empate
determinístico por JID.
**Commit:** `feat(bridge): correct chat filters and rich preview/badge roles`.

### Task 38: PrivacyModel + ContactModel — combos honestos e dados de info
**Files:** `src/bridge/privacy_model.rs`, `src/bridge/contact_model.rs`.
**Referencia:** labs/whatsnative/crates/core/src/chat/contact.rs:32 — is_business
**Change:** PrivacyModel consome os estados honestos da Task 28
(indisponível ≠ nome vazio); row `messages` só se provada no T02;
`contact_blacklist` sai dos combos se não houver picker (T02/28).
ContactModel: role `username`, `avatarUrl` real do cache (hoje `''`
hardcoded), dados p/ mídia/links/docs do info (query da Task 9.viii),
`isBusiness`+campos p/ a seção business.
**Test:** fetch falho mostra indisponível; avatar de contato conhecido
não-vazio; media query só do chat A/kind X.
**Commit:** `feat(bridge): honest privacy states and contact info roles`.

## W9 — Bridge conversa (dono `message_model.rs`+`status_model.rs`+`notifier.rs`+`calls_model.rs` novo, sequencial)

### Task 39: MessageModel — status roles, busca, player único, pin
**Files:** `src/bridge/message_model.rs` (só este — ficheiro disputado, sequencial).
**Referencia:** labs/whatsnative/crates/gui/src/app/media_ctl.rs:498 — set_speed
**Change:** separar `server_ack` de `sent` e `played` de `read` em roles
explícitas p/ ícones (Task 41 consome); role `mediaState`
(failed/expired p/ retry); coordenador de **player único** de áudio
(2ª pausa a 1ª) + velocidade persistida; `pinMessage`/`MsgOp::Pin`
sobre a coluna da Task 9 (API da crate conforme T02); invokable de
busca na conversa e jump index-by-id (consumido na Task 53); abrir
view-once **expondo bytes ao viewer antes de consumir** (P0 da análise:
hoje `ConsumeViewOnce` descarta e o ChatPage consome sem exibir —
corrigir aqui: payload só ao fechar o viewer).
**Test:** probe por status (ícone+Accessible.name, played='Listened');
2ª bolha pausa a 1ª; pin→delta na lista+unpin limpa; view-once: 1ª
abertura expõe mediaId/kind sem vazar em galeria, 2ª = Opened.
**Commit:** `feat(bridge): status roles, single audio player, pin and safe view-once open`.

### Task 40: StatusModel + Notifier + CallsModel
**Files:** `src/bridge/status_model.rs`, `src/bridge/notifier.rs`, `src/bridge/calls_model.rs` (novo).
**Referencia:** labs/whatsnative/crates/gui/src/app/status.rs:952 — mark_shown_status_seen
**Change:** StatusModel: markSeen **por id de segmento** (Task 9.v),
revogar qualquer segmento próprio (menu no viewer), reply DM quotado
via `sendStatusReply` reusando quote (modelo de audiência conforme ADR
da análise §6.6 — se o modelo for o do servidor, picker AllowList
explícita; se local fail-closed, manter e documentar); estilo de
text-status recebido (bg/font) em roles. Notifier: `is_mention`
(agora existe, Task 13) com título "Mentioned in X" p/
muted/arquivado, dedupe (chat,id,sender) + tag por conversa, clique
abre conversa (sinal consumido na Task 42). CallsModel (novo):
controller sobre a fachada da Task 31/32 (estado, roster, mute/camera/
end) + bridge de frames só se o T02 provar o video-plane.
**Test:** store 1-de-3 segmentos vistos; reply vai p/ DM quotado e
nunca p/ `status@broadcast`; muted+mention dispara, muted sem menção
não; replay de notificação = 1 popup; chamadas: sinais abrem overlay.
**Commit:** `feat(bridge): status seen/reply, mention-aware notifier, calls controller`.

## W10 — Shell QML (dono único `Main.qml`+`ReadyPage.qml`+`NavRail.qml`, sequencial)

### Task 41: ReadyPage — presença viva, banner desconectado, clique-notificação
**Files:** `src/qml/ReadyPage.qml` (só este; dono único).
**Referencia:** labs/whatsnative/crates/gui/src/components/chat_header.rs:144 — last_seen
**Change:** ligar as props de presença hoje mortas (header 1:1
subtitle + grupo "N membros" com `last_seen` da Task 10); banner
`Disconnected{reason}` + Retry/Reconnect (Tasks 17/18); handler do
clique de notificação → `openChat` (Task 40); handler `onE2eeInfo`
abrindo o security dialog do chat (hoje link morto). Nada de atalhos
ainda (Task 42) para manter a sequência legível no mesmo ficheiro.
**Test:** probe: evento com ts → header "last seen hoje 09:41";
clique na notificação abre a conversa certa.
**Commit:** `feat(qml): live presence, disconnect banner and notification open in ReadyPage`.

### Task 42: Shell — atalhos globais, badges por destino, preservação, breakpoints
**Files:** `src/qml/ReadyPage.qml`, `src/qml/Main.qml`, `src/qml/nav/NavRail.qml`.
**Referencia:** labs/whatsnative/crates/gui/src/components/nav_rail.rs:20 — render_nav_rail
**Change:** camada global de atalhos (`Ctrl+K` foco busca lista,
`Ctrl+Shift+F` busca global, `Ctrl+F` busca na conversa, `Ctrl+,`
Settings, `Ctrl+/` atalhos, `Ctrl+Shift+S/P` starred/pinned,
`Ctrl+1..5` destinos, `Ctrl+Q`, PgUp/Dn scroll) — um único `Shortcut`
contexto com cadeia Esc ordenada; badges por destino de
`unread_by_destination` (Task 37) no `NavRail`; mapa
seção→{jid,scroll} preservando a conversa aberta ao trocar de seção
(sem pop à depth 0); breakpoints 3 níveis
(mobile<600 tabela/desc/desktop) removendo o `minimumWidth 1024` fixo;
rail bottom-bar em mobile, oculta com conversa aberta; persistir
última seção/conversa (item oficial-only). Accessible completo nos
botões-ícone do ReadyPage (hoje 0 em 791 linhas).
**Test:** qmltest keyClick: foco vai p/ busca, Ctrl+3 muda seção e
volta restaura chat+foco; offscreen 400px single-column, 700px tablet,
1200px labelled, 0 warnings; varredura ícone sem nome falha.
**Commit:** `feat(qml): global shortcuts, per-destination badges, responsive shell`.

## W11 — Lista QML (dono `src/qml/chats/*`, sequencial)

### Task 43: ChatListPage/Delegate — chips, previews, teclado, empty-states
**Files:** `src/qml/chats/ChatListPage.qml`, `src/qml/chats/ChatDelegate.qml`.
**Referencia:** labs/whatsnative/crates/gui/src/app/chats.rs:22 — ChatFilter
**Change:** chips visíveis All/Unread(n)/Favorites/Groups/Pinned
reusando `requestChatFilter` (labels/locked ficam no menu ⋯);
debounce 150ms no campo de busca; preview typing>draft>mensagem
(consome `previewKind` da Task 37) com ticks reais, glyph mídia+
duração+caption, selo Channel, `(You)`/`#hash`, selo menção @;
teclado Up/Down/Enter+`ensureVisible`; comunidades com toggle/indent
(`parent_community` já gravada); empty-states com ações (Clear search/
Show all/New chat). Filtro `archived=0` já corrigido no store/bridge.
**Test:** tst: chip Unread filtra+mostra count; digitar rápido = 1
reload; Down,Down,Return abre a 2ª conversa; draft com espaços é
ignorado e typing vence draft; audio 14s = "Voice message · 0:14".
**Commit:** `feat(qml): visible filter chips, rich previews and keyboard list nav`.

## W12 — Conversa QML (dono `ChatPage.qml`)

### Task 44: ChatPage — typing delegate, sistema centrado, prefetch, divisor
**Files:** `src/qml/chat/ChatPage.qml` (só este).
**Referencia:** labs/whatsnative/crates/core/src/presence.rs:53 — typing
**Change:** TypingDelegate (3-dots 1:1; grupo com nomes+overflow "+N",
<em>recording</em> distinto) consumindo a Task 10 — e estado vazio que
**não** engole o typing (não repetir o bug do WN); presença no header
já ligada na Task 41 (só consumir aqui); prefetch lookahead 8 linhas
antes do topo (+PAGE_SIZE 50 alinhando com o WN, decisão na task);
divisor "mensagens novas" ancorado na 1ª não-lida reusando a posição
Center atual; drag-drop subido da Pane para a janela da conversa com
prévia (envio imediato hoje cai só no composer). Jump-to-message por
id (infra da Task 39) consumido por starred/busca.
**Test:** grupo com 3 typists mostra "Ana, Marcos +1"; chat vazio+
typing mostra a bolha; loadOlder dispara antes de `atYBeginning`;
divisor só na 1ª não-lida.
**Commit:** `feat(qml): conversation typing, system rows, prefetch and unread divider`.

## W13 — Bolhas/conteúdo QML (dono `MessageDelegate.qml`+`content/*`+`media/*`, sequencial)

### Task 45: MessageDelegate — nome/meta/ticks corretos
**Files:** `src/qml/chat/MessageDelegate.qml`, `src/qml/elements/MessageBackground.qml`.
**Referencia:** labs/whatsnative/crates/core/src/message_status.rs:88 — Listened
**Change:** nome do remetente só em grupo+início do run (hoje toda
bolha incoming, até 1:1); meta (hora+ticks) inline no fim da última
linha; ticks icónicos por status com as roles da Task 39
(`Kirigami.Icon`, `Accessible.name` incl. Listened) separando
pending/failed e sent/server_ack; tokens de bolha nomeados via
`Kirigami.Theme` (sem tint ad-hoc — contraste provado na Task 55);
retry só em failed (já existe), selo view-once→consumido, selo
listened. Linhas de sistema centradas consumindo os kinds da Task 14.
**Test:** probe 1:1 sem nome e grupo 2ª bolha sem nome; bolha "oi" = 1
linha texto+padding; probe por status (ícone+nome acessível).
**Commit:** `feat(qml): sender-name/meta/tick correctness in message bubbles`.

### Task 46: Content — poll/event/sticker/business/location primitivas ligadas
**Files:** `src/qml/chat/content/PollContent.qml`, `src/qml/chat/content/EventContent.qml`, `src/qml/chat/content/StickerContent.qml`, arquivo business novo em `content/`, `src/qml/chat/ContactCardContent.qml` (se existir nesse path; senão o ficheiro do card atual).
**Referencia:** labs/whatsnative/crates/gui/src/components/message_bubble/poll.rs:28 — PollContent
**Change:** voto single+trocar (handlers da Task 26, rollback visível);
multi-choice **desabilitado com aviso honesto** até ballot
sincronizado; RSVP enviar + minha resposta/contagens (Task 25/26);
detalhe quem reagiu como sheet sobre o store (item oficial-only,
barato aqui) e lista de convidados se o store já tiver os dados;
sticker: `AnimatedImage` com pausa fora de tela/reduce-motion,
desembrulhar Lottie, classificar `sticker_pack` (hoje Unsupported);
business display-only (template/buttons/list/interactive) com botões
disabled+notice, produto com card, pagamento só informativo;
live-location pin in-place; evento com coords clicáveis; vCard
múltiplo (Task 27) mantendo o card atual.
**Test:** clicar votar grava `myVote` e troca ao revotar; RSVP `going`
persiste; pack message renderiza; botões business disabled não disparam.
**Commit:** `feat(qml): live poll/event/sticker/business content primitives`.

### Task 47: Media content — áudio fiel, vídeo inline, GIF/sticker animados
**Files:** `src/qml/chat/media/AudioContent.qml`, `src/qml/chat/media/VideoContent.qml`, `src/qml/chat/media/ImageContent.qml`, `src/qml/chat/media/FileContent.qml`, `src/qml/chat/media/StickerContent.qml` (paths reais do inventário).
**Referencia:** labs/whatsnative/crates/audio/src/waveform.rs:7 — generate_waveform
**Change:** AudioContent com Canvas waveform64 (roles da Task 12),
seek na onda, chip 1/1.5/2× persistido trocável a meio, coordenação
de player único (Task 39) e emissão de played ao tocar (Task 19);
vídeo com play/pause inline na bolha (poster+duração) + erro/retry;
GIF com loop ao tocar (flag `isAnimated`) sem autoplay eterno;
documento com nome real+caption separadas+save-as/reveal (consome
Task 20/12); retry de mídia failed/expired na bolha.
**Test:** qmltest: clique a 50% da onda faz seek; chip cicla
velocidade; 2º áudio pausa o 1º; GIF com `frameCount>1` toca/pausa.
**Commit:** `feat(qml): waveform audio player, inline video and animated media bubbles`.

## W14 — Composer QML (dono `Composer.qml`)

### Task 48: Composer — confirmação de envio, draft, typing-out, Ctrl+Enter
**Files:** `src/qml/chat/Composer.qml` (só este).
**Referencia:** labs/whatsnative/crates/gui/src/app/attaching.rs:596 — take_reply_draft
**Change:** (i) confirmação pré-envio unificada p/ picker/drop/paste:
prévia+caption (campo real, Task 20)+send-as image/document+toggle
view-once (Task 21)+toggle PTT; paste de imagem/arquivo do clipboard
hoje ausente (backlog no ficheiro); (ii) draft persistido por conversa
ao trocar/sair e restaurado no open (coluna da Task 9.iv; swap que
**nunca** vaza texto entre chats — teste obrigatório A→B→A); (iii)
typing outgoing `composing/paused 2,5s` no `onTextChanged` (motor já
pronto, Task 19); (iv) `Ctrl+Enter` = nova linha (hoje envia — bug);
`kindForUrl` mp3/ogg/opus→audio (hoje vai p/ document); webp→sticker
para o picker da Task 46.
**Test:** probe: nada envia antes de Confirmar; paste envia 1×; troca
A(draft)→B vazio→A restaura sem vazar; FakeLink regista 1 composing +
paused; Ctrl+Return não envia; tst_Composer atualizado.
**Commit:** `feat(qml): send confirmation with caption, per-chat drafts and typing-out`.

### Task 49: Composer — menções, emoji picker, PTT painel, pin/reply completos
**Files:** `src/qml/chat/Composer.qml`, `src/qml/chat/MessageContextMenu.qml`.
**Referencia:** labs/whatsnative/crates/gui/src/app/mod.rs:3499 — mention_candidates
**Change:** popup @ com participantes reais (máx 6) enviando JIDs
(format_mentions na leitura/caption/quote é backend Task 13 — aqui só
o gesto+envio); emoji picker completo no cursor sem perder seleção;
painel PTT (segurar p/ gravar, lock/swipe, cancelar,<1s/teto 600s,
prévia antes de enviar — oficial-only além do toggle do WN, sobre o
backend da Task 33); reply strip com snippet sender+body e quote
completo (Task 20) + swap de draft ao editar; menu da mensagem com
Pin/OpenLink/Retry completos (pin da Task 39, guards da Task 20,
confirmação de apagar-p/-todos com diálogo); swipe-to-reply na bolha
fica **fora** (gesto mobile, §5 — hover actions na Task 50).
**Test:** menção emite `mentioned_jid` no FakeLink; emoji entra no
cursor; PTT <1s recusado com aviso; menu pin/unpin visível no painel.
**Commit:** `feat(qml): mentions, emoji picker, PTT panel and complete message menu`.

### Task 50: Hover actions nas bolhas
**Files:** `src/qml/chat/MessageDelegate.qml` — **atenção**: este ficheiro é da W13; esta task é a última da sequência W13/W14 e só começa depois da Task 45 fechar (mesmo ficheiro = mesma onda lógica, ordem 45→50 registada aqui por dependência do menu).
**Referencia:** labs/whatsnative/crates/gui/src/app/messages.rs:107 — hover
**Change:** ações no hover (reagir/reply/copiar) como no WN
(`reactions.rs` hover), só `Kirigami.Theme/Units`, com Accessible.name.
**Test:** hover emite reply/react; teclado alcança as mesmas ações.
**Commit:** `feat(qml): hover actions on message bubbles`.

## W15 — Viewer QML (dono `MediaViewer.qml`)

### Task 51: MediaViewer completo + controlos de vídeo + zoom
**Files:** `src/qml/chat/MediaViewer.qml`, e o invokable de salvar em
`src/bridge/message_model.rs` **só se** já não existir (se exigir tocar
o bridge, volta à W9 como task separada antes desta).
**Referencia:** labs/whatsnative/crates/gui/src/platform/download.rs:69 — safe_name
**Change:** galeria prev/next (←/→ também) + contador + autor/data +
caption rolável; salvar em Downloads com `safe_name` anti-traversal
(padrão WN) reusando a infra de `platform/` existente; controlos de
vídeo no viewer (play/pause/seek slider+tempos/volume/fullscreen);
zoom pinch/wheel 1..4 (oficial-only, barato aqui); scrim sempre escuro
fixo; view-once exibido sem persistir `mediaUrl` e consumido ao fechar.
**Test:** probe 3 imagens: step+contador+salvar cria ficheiro com nome
seguro; vídeo: play/seek/mute; wheel zoom>1 e reset; view-once some
após fechar e não aparece na galeria.
**Commit:** `feat(qml): full media viewer with gallery, save, video controls and zoom`.

## W16 — Telas restantes (dono `updates/onboarding/settings/info/groups/starred/media/calls` QML, sequencial)

### Task 52: Onboarding honesto + tela logged_out offline
**Files:** `src/qml/onboarding/PairQrPage.qml`, `src/qml/onboarding/PairCodePage.qml`, página `logged_out` nova em `src/qml/onboarding/`, `src/qml/Main.qml` (só o registo da página — depois da W10).
**Referencia:** labs/whatsnative/crates/gui/src/views/pairing.rs:46 — render_pairing_view
**Change:** QR com relógio parede + barra + warning <25% (consome
`issued_at` da Task 35, aposentar Timer local); código com countdown
próprio + estado expirado com "Get a new code" (hoje sem saída);
instruções 1-2-3; banner TemporaryBan traduzido; Syncing com barra de
`sync_progress`; tela logged_out com motivo persistido + "Read local
history offline"/"Pair again", lista legível com `can_send=false`;
botão de logout voluntário **habilitado só agora** (Tasks 15/35) com
`Kirigami.Dialog` destrutivo nomeando a consequência, label distinta
de "trocar de conta".
**Test:** issued_at antigo → remaining bate no relógio; código expira
sem `qrExhausted`; tela logged_out mostra o motivo; confirmar logout
= 1×, cancelar = 0×.
**Commit:** `feat(qml): honest pairing countdowns and offline logged-out screen`.

### Task 53: Updates — StoryViewer completo (reply, segmento, audiência)
**Files:** `src/qml/updates/StoryViewer.qml`, `src/qml/updates/StatusComposer.qml` (ou o ficheiro atual do composer), `src/qml/updates/UpdatesPage.qml`.
**Referencia:** labs/whatsnative/crates/gui/src/components/status/view.rs:49 — render_status_view
**Change:** auto-advance com duração real do vídeo (hoje 5s fixo);
mark-seen por segmento (Task 40) com pills; reply privado DM quotado
quando `!isOwn` (nunca p/ broadcast); revogar qualquer segmento
próprio no viewer (backend pronto); estilo text-status recebido
(bg/font das roles); ring segmentado + tick de expiração na lista;
composer com picker de audiência completo (except/only/close, vazio
bloqueia) conforme o modelo decidido (§6.6) — se server-setting,
AllowList explícita senão setting; se local, resolver recipients
existente com UI nova. Ver quem viu/reagir só se o spike T02 provar
receipts (senão placeholder honesto, sem botão morto).
**Test:** vídeo fake 12s não avança aos 5s; reply emite DM quotado;
revogar segmento do meio; audiência só-contacts exclui o denylist.
**Commit:** `feat(qml): story viewer reply/segment-seen and audience picker`.

### Task 54: Info/grupos/contatos QML — ligar o que o backend já tem
**Files:** `src/qml/info/*`, `src/qml/groups/*` (incl. `InvitePage.qml`, drawer de grupo), `src/qml/settings/AccountPage.qml` (só foto/erros).
**Referencia:** labs/whatsnative/crates/gui/src/app/member_label_dialog.rs:74 — begin_member_label_dialog
**Change:** grupos: ligar `isAdmin`/announce/locked reais da Task 37
(hoje `isAdmin:false` em `ReadyPage:296-306` — a flag muda aqui, após
W10 sem tocar o ReadyPage de novo: o wiring final é uma propriedade
ligada nesta onda); campos subject/desc editáveis respeitando locked;
picker de Add membros reusando o seletor de contatos (hoje cai no
link); diálogo de confirmação do reset de convite; estado
"aguardando aprovação" no join; nomes de participantes resolvidos
(hoje `name:''`); member-label dialog portado (único GUI-only WN);
seletor de timer efémero 24h/7d/90d (fonte da Task 11, setter da
Task 29 se provado); foto de grupo só se provada no T02.
Contatos/info: mídia/links/docs por conversa com grade tocável →
MediaViewer (query Task 9.viii; substitui `MediaGrid` placeholder);
refresh ao abrir + avatar tocável abre cheia; `@username` alheio
(Task 30) e edição de nome salvo; seção business quando `isBusiness`;
cartão de contato acionável (abre a conversa; enviar cartão só se
T02 provar); diálogos de confirmação block/report com contexto
(msg_id/ts da última recebida) e checkbox report+block; aviso de
identidade mudada tocável (Task 36 já emite o notice — aqui o destino).
Security-code por participante em grupos reusando o dialog 1:1.
**Test:** participante admin vê botões e toggle announce persiste;
reset pede confirmação e muda o link; join pending mostra estado sem
ativar chat; info abre grade e toca o viewer; cancelar block = 0
comandos; foto PNG mostra erro e desfaz o preview.
**Commit:** `feat(qml): group admin UI, contact info media and guarded block/report`.

### Task 55: Settings reais — notificações, storage, privacidade UI, sobre/ajuda
**Files:** `src/qml/settings/NotificationsPage.qml`, `src/qml/settings/StoragePage.qml`, `src/qml/settings/PrivacyPage.qml`, `src/qml/settings/GeneralPage.qml`, `src/qml/settings/AboutPage.qml`, `src/qml/settings/HelpPage.qml` (novo), hub em `src/qml/settings/SettingsPage.qml`.
**Referencia:** labs/whatsnative/crates/gui/src/app/settings.rs:28 — Notifications
**Change:** NotificationsPage real: master/preview/som/mentions-only/
call persistidos e **consumidos pelo notifier** (suprimir/omitir body;
teste negativo obrigatório — placeholder P3 atual vira motor, não
toggle morto); Storage real: uso medido DB+mídia por conta + limpar
cache mantendo histórico (epoch anti-troca-conta ao portar, padrão WN);
PrivacyPage: rows conforme T02/28 (messages só se provado; card
Encryption; estados indisponíveis visíveis; remover `contact_blacklist`
dos combos se decidido na Task 28); editor de audiência de status
(consome Task 53); General: toggles auto-download por tipo/rede
(Task 23), keep-archived, Enter-envia; atalhos como tabela read-only;
About com `CARGO_PKG_VERSION`+repo/licenças; HelpPage local (parear/
logs/risco de ban) sem backend. Appearance/dispositivos: só com
decisão de produto (KDE tema vs preset WN) e calls (Task 57) — não
portar por portar. Multi-conta UI (Add/Switch/Remove/seletor por
conta) entra **só** com o ADR T01 fechado (comandos na W3/bridge já
preparados aí) e preservando SQLCipher+oo7 por conta.
**Test:** toggle off/preview-off → notifier não emite/sem body;
storage soma bytes semeados e clear remove ficheiros mantendo rows;
privacy indisponível renderiza estado, não combo vazio.
**Commit:** `feat(qml): real notifications/storage settings, privacy rows and about/help`.

## W17 — Busca e chamadas UI (ficheiros novos/donos próprios)

### Task 56: Busca global + na conversa + galerias (overlay novo)
**Files:** `src/qml/search/GlobalSearchOverlay.qml` (novo), `src/qml/chat/ChatPage.qml` (só a barra — depois da W12, sequencial), `src/qml/media/MediaPage.qml`, `src/qml/info/MediaGrid.qml` (se ainda placeholder após a Task 54, esta task o substitui).
**Referencia:** labs/whatsnative/crates/chat-store/src/fts.rs:148 — search_messages
**Change:** global ponta a ponta sobre o FTS saneado (Task 8):
`search_messages(query,chat?,has_media,limit)→SearchHit{chat,id,
snippet,sender,ts}` + invokable (W9) + overlay `Ctrl+Shift+F`
debounce 220ms + jump por index-by-id (fora da janela carregada:
paginar até o id ou sinalizar honestamente como o WN); busca na
conversa com contador prev/next wrap sobre as linhas carregadas;
galeria global com `MediaFilter` (image/video/audio/doc/sticker);
abas mídia/links/docs por conversa (extração de links) — item que
não existe em nenhum dos dois, sobre a query da Task 9.viii; painel
pinned (consome Task 39) ao lado do starred existente na busca.
Highlight do termo e filtros data/autor ficam fora (sem fonte oficial
§5; snippet do FTS já dá contexto).
**Test:** digitar→hit→abre conversa+foco; wrap x/y na conversa; filtro
document esconde imagens na grade; locked nunca vaza nome/preview.
**Commit:** `feat(qml): global and in-conversation search with media galleries`.

### Task 57: Chamadas UI — CallCard, lista, registro, call-link, dispositivos
**Files:** `src/qml/calls/CallsPage.qml`, `src/qml/calls/CallCard.qml` (novo), botões em `src/qml/chat/ChatPage.qml` (só sinais, após W12), settings de dispositivos em `src/qml/settings/*` (após Task 55).
**Referencia:** labs/whatsnative/crates/gui/src/app/calls.rs:17 — CallCard
**Change:** CallsPage real substituindo o placeholder: abas All/Missed
(duração/hora, tap abre a conversa); CallCard overlay arrastável com
clamp→pill (padrão WN in-app, não PiP do SO) + controlos mute/camera/
end + vídeo remoto/local inset com toggles (frames só se a Task 31/40
provar o video-plane; placeholders honestos até lá); grupo em roster
grid + strip de call-waiting; ecrã de saída Calling/Ringing/Cancel;
ringtone com dono único e sinais do Notifier religados (hoje
templates mortos); registro na conversa com tap call-back (Task 32);
call-link **entrar** (validar/preview/consent/join); criar call-link
e screen-share/add-participant ficam disabled com tooltip explicando
o spike pendente (não prometer). Atalhos de chamada (Enter/Esc,
`Ctrl+Shift+M` mute) na camada da Task 42 — registo aqui como extensão
dessa task, sem segundo dono.
**Test:** drag+clamp do cartão; mute/end emitem 1× cada; histórico
All/Missed filtra; call-back abre o composer; join com link inválido
não chama o link.
**Commit:** `feat(qml): calls UI — history, in-call card, waiting strip and call-link join`.

## W18 — Transversal (i18n, tema/a11y, chats trancados, testes/CI)

### Task 58: Catálogo i18n pt_BR shipped + plurais nomeados
**Files:** `po/` (novo: `whatsappplasma.pot`, `pt_BR.po`), `CMakeLists.txt` (install dos `.qm`), `src/bridge/kde_shim.rs`/`cpp` (domínio), seletor em `src/qml/settings/GeneralPage.qml`.
**Referencia:** labs/whatsnative/crates/gui/src/app/accounts.rs:127 — status_key
**Change:** extrair com xgettext (QML+cpp+Rust) as 665+ `i18nc` atuais
e as novas das waves anteriores; gerar `.qm` no build e shippar;
corrigir plurais nomeados (`i18ncp` nos pontos de unread, placeholders
nomeados onde a ordem importar); seletor EN/PT no app **só depois**
do catálogo (antes é placebo — padrão WN 718 chaves). Sem isto, i18n
no produto é só EN na prática.
**Test:** carrega pt_BR e `i18nc('@title',…)` ≠ EN; placeholders `%1`
preservados; smoke com locale pt_BR sem warnings.
**Commit:** `feat(i18n): ship pt_BR catalog with named plurals and language selector`.

### Task 59: Tema/a11y — zoom, tokens+contraste, high-contrast, tray state
**Files:** `src/qml/elements/MessageBackground.qml` (após W13), `src/qml/settings/AppearancePage.qml` (novo, se decisão KDE permitir), `src/cpp/tray.cpp`+`src/desktop/tray.rs`, `src/bridge/chat_list_model.rs` (só o sinal de conexão p/ tray, após W8).
**Referencia:** labs/whatsnative/crates/gui/src/theme/palette.rs:411 — contrast
**Change:** zoom de fonte do app 11–24 (`pixelSize` via setting da
Task 35) sem prometer seletor de tema KDE; tokens de bolha próprio/
outro com teste WCAG ≥4.5:1 claro/escuro (padrão WN) — o grep de
literais de cor continua gate; scrim já fixo na Task 51; tray com
ícones conectado/offline/NeedsAttention e `shown=0` offline; papel de
parede de conversa (cor/imagem) como item oficial-only só se houver
espaço — senão adiar explicitamente, não fingir. Fontes/RTL/reduced-
motion: testar ar/he e registar resultado; sem implementação se o Qt
delegar (documentar).
**Test:** zoom 1.5× persiste e renderiza; contraste dos dois tokens
≥4.5 nos dois modos; tray muda de ícone com o estado; locale ar/he
sem quebra de layout (ou limitação documentada).
**Commit:** `feat(qml): font zoom, contrast-tested bubble tokens and tray connection states`.

### Task 60: Auth real de chats trancados + auto-relock
**Files:** `src/bridge/chat_list_model.rs` (substituir `unlock()` sem auth na `:841`), `src/qml/chats/ChatPage.qml` botão de sessão (só o gesto).
**Referencia:** labs/whatsie/src/core/app_lock.h:32 — verifyPasscode
**Change:** autenticação via SO (polkit/biometria) — cancelar/falhar
mantém locked com nomes/ts/conteúdo retidos (como hoje na falha);
auto-relock ao perder foco/trocar de seção. Hoje quem tem a sessão
aberta destranca sem prova: é débito de segurança, não cosmético.
**Test:** cancel/falha mantém a linha trancada (estender os testes de
locked em `message_model`/`chat_list`); sucesso destranca 1×; auto-
relock ao trocar de seção.
**Commit:** `fix(security): require OS auth to unlock locked chats, with auto-relock`.

### Task 61: Harness QML honesto + CI + FakeLink compartilhado
**Files:** `tests/labs_wave1_qml.rs`, `tests/l2_chat_qml.rs` (skip→falha sem runner), `tests/tst_*.qml` órfãos a ligar (Avatar, ChatTime, ChatDelegateDate, Composer, MessageBackground, Labels, ChatMedia), `.github/workflows/ci.yml` (novo), `src/backend/*_mock` → `FakeLink` compartilhado (piloto: privacy).
**Referencia:** labs/whatsnative/.github/workflows/ci.yml:113 — nextest
**Change:** sem `qmltestrunner`, os testes QML **falham** em vez de
skip silencioso; ligar os órfãos ao harness; CI com `cargo test` +
qmltestrunner no `nix develop` (molde do `ci.yml` do WN: nextest se
disponível); migrar mocks locais por domínio para o `FakeLink` do
actor (começar por privacy; os restantes migram entrando nas suas
tasks). Esta task pode começar **cedo em paralelo** (ficheiros
disjuntos) — é pré-requisito de qualquer claim de cobertura, mas não
bloqueia as waves de produto.
**Test:** meta-teste: `cargo test` sem runner falha (não pula); CI
verde no fork; piloto privacy usa FakeLink e propaga erro.
**Commit:** `test(ci): honest QML harness, CI gate and shared FakeLink`.

### Task 62: Cobertura dos buracos — business, áudio/vídeo playback, comunidades
**Files:** `src/store/business.rs` (testes; hoje 0), `tests/` p/
áudio/vídeo/comunidades (tst play/seek/waveform, hierarquia pai/filho).
**Referencia:** labs/whatsnative/crates/chat-store/src/business.rs:166 — business_content
**Change:** fechar os vazios medidos na análise §4.12: testes de
`business_profile`/products round-trip com chave fixa (espelho de
`labels.rs`); playback de áudio/vídeo exercitado nos testes das
Tasks 47/51 (não duplicar — aqui só o que faltar); comunidades backend
+ hierarquia no store p/ o toggle da Task 43. Chamadas completas ficam
na Task 57 + testes da Task 32, não aqui.
**Test:** `cargo test business` verde com round-trips reais; tst de
hierarquia de comunidades (colapsar esconde filho, busca expande).
**Commit:** `test(store): business round-trips and community hierarchy coverage`.

## Sequência-resumo e regras de paralelismo

1. W0 (T01–T04) primeiro; T02 bloqueia T21–T23, T26, T29 (parcial),
   T31, T40 (frames), T54 (foto/approval), T55 (rows provadas).
2. Depois W1→W9 em cadeia (store→intake→protocolo→envio→domínio→
   backends→bridges). T61 (harness) pode correr em paralelo desde já.
3. QML em cadeia por ficheiro: W10→W11→W12→W13(45→46→47)→W14→W15→W16→W17.
   A exceção registada é a Task 50 (hover) como fecho explícito da
   sequência sobre `MessageDelegate.qml` (45→50).
4. W18 (T58–T62) fecha: i18n depois do catálogo, auth de locked, CI.
   T58 não bloqueia features (strings já nascem via `i18n()`), mas
   bloqueia qualquer claim "produto traduzido".

## Riscos que mudam estimativas (revisitar a cada spike)

- API da crate: pin/forward-mídia/voto/RSVP/favorito-sticker/voip/
  privacy-values podem exigir bump de `whatsapp-rust` — vira outra
  feature, não detalhe. Decidir no T02 antes de comprometer prazos.
- Transporte whole-buffer: chunk progress mexendo em trait/session
  pode regredir download/upload cifrado+reupload provados (T04).
- View-once/ephemeral: exibir sem persistir `mediaUrl`, sem vazar em
  galeria/forward/cache; sweep só com fonte confiável (T11).
- Writer triplo no store: a migração p/ writer único (fora do escopo
  destas tasks se a Task 1 decidir mitigação) é a maior mudança do
  programa — só com prova de estresse que reproduza `SQLITE_BUSY`.
- Votos selados: gravar hash errado conta na opção errada em silêncio
  (T25 é o único teste que pega).
- Vazamento de previews em locked/muted nas Tasks 19/40/56: manter os
  testes de supressão de notificação como gate intocável.
- Regressões de vantagens nossas: location/order/catálogo, "
  mídia cifrada, reply inline — portar só onde o WN vence (análise §3).




