# Spike S1 (Task 2) — superfície real da crate `whatsapp-rust` v0.8.0 pinada

Data: 2026-12-10. Branch: `feat/2026-12-10-whatsnative-w1`.
Método: leitura direta do checkout pinado, localizado via
`nix develop --command` + `cargo metadata --locked`:
`~/.local/share/cargo/git/checkouts/whatsapp-rust-6e26428647c827f3/f326af6/`
(rev `f326af6` "fix(release): preserve the 0.8.0 baseline after squash merge",
tag `v0.8.0`). Logo abaixo, `$CRATE` = essa raiz. Nosso pin:
[../../../Cargo.toml](../../../Cargo.toml:32) —
`whatsapp-rust = { git = "...", tag = "v0.8.0", features = ["voip", "tracing"] }`.

Feature `voip` da crate (`$CRATE/Cargo.toml:275`):
`voip = ["voip-mlow", "voip-libopus", "voip-relay-native"]` — já ligada no
nosso `Cargo.toml`, nenhum bump de feature necessário para chamadas.

## Tabela existe / não-existe

| Item | Existe? | Evidência (`file:line` na crate) |
|---|---|---|
| voip place (1:1) | SIM | `$CRATE/src/client/voip.rs:1219` `pub fn call(peer) -> OutgoingCall`; builder `.audio(src, sink).start()` em `$CRATE/src/voip/facade.rs:864` |
| voip accept | SIM | `$CRATE/src/client/voip.rs:1208` `pub fn accept(incoming) -> AcceptCall` |
| voip reject/terminate | SIM | `$CRATE/src/client/voip.rs:1127` `reject`, `:2088` `terminate` |
| voip vídeo (plane) | SIM (encoded) | `$CRATE/src/voip/facade.rs:180` builder `.video(source, sink)` — `VideoSource`/`VideoSink` H.264 **fornecidos pelo app**; crate não captura câmera |
| voip screen-share | SIM (sinalização) | `$CRATE/src/voip/facade.rs:4280` `CallHandle::start_screen_share`, `:4296` `stop_screen_share`; `$CRATE/src/client/voip.rs:1888` `Voip::set_screen_share`. Captura de tela (portal PipeWire) é do app |
| voip grupo/call-link | SIM | `$CRATE/src/client/voip.rs:1226` `group_call`, `:1234` `group_call_by_id`, `:1240` `call_link` |
| `Groups::set_ephemeral` | SIM | `$CRATE/src/features/groups.rs:2823` `(jid, expiration: u32)`; 0 desliga |
| approval (membership approval) | SIM | `$CRATE/src/features/groups.rs:2837` `set_membership_approval(jid, MembershipApprovalMode)` + requests/approve/reject na mesma região |
| add-mode de membro | SIM | `$CRATE/src/features/groups.rs:2958` `set_member_add_mode(jid, MemberAddMode)`; campo lido em metadata `$CRATE/src/features/groups.rs:712` |
| foto de grupo | SIM | `$CRATE/src/features/groups.rs:3206` `set_profile_picture(group, jpeg_bytes)`, `:3222` `remove_profile_picture`, `:3171` `get_profile_pictures` |
| `PrivacyCategory` (valores) | SIM, 9+Other | `$CRATE/wacore/src/iq/privacy.rs:64` — `Last, Online, Profile, Status, GroupAdd, ReadReceipts, CallAdd, Messages, DefenseMode, Other(String)` |
| privacy `messages` | SIM | wire `"messages"` `$CRATE/wacore/src/iq/privacy.rs:716`; valores válidos só `all|contacts` (`is_valid_value`, mesmo arquivo `:100` aprox.) |
| privacy `calladd` | SIM | wire `"calladd"` `$CRATE/wacore/src/iq/privacy.rs:715`; valores `all|known|contacts` |
| privacy `blacklist` (categoria) | NÃO | não há variante `Blacklist`. `contact_blacklist` é um **valor** (`PrivacyValue`), válido só para `Last/Profile/Status/GroupAdd` — ver D4 abaixo |
| About vs Status (2 categorias) | NÃO — fundidas | categoria única `Status` wire=`"status"`, doc "About/status text visibility" `$CRATE/wacore/src/iq/privacy.rs:74`. Não existe categoria `about` |
| send contact | SÓ via proto genérico | sem fachada `send_contact` (query §queries retornou 0). `Client::send_message(to, wa::Message)` `$CRATE/src/send/mod.rs:1659` aceita `contactMessage` (`$CRATE/waproto/src/whatsapp.proto:2963`, tipo `:3350`) |
| send product | SÓ via proto genérico | idem; mediatype `"product"` em `$CRATE/wacore/src/send/classify.rs:436` |
| send order | SÓ via proto genérico | idem; mediatype `"order"` `$CRATE/wacore/src/send/classify.rs:433` |
| send payment | SÓ via proto genérico | família paymentfields classificada como stanza `text` `$CRATE/wacore/src/send/classify.rs:176`; nenhum fluxo de pagamento (transferência) na API |
| status: enviar texto/imagem/vídeo/raw | SIM | `$CRATE/src/features/status.rs:131` `send_text`, `:160` `send_image`, `:186` `send_video`; audiência via `audience()` no mesmo arquivo (~`:115`) + `StatusPrivacySetting` (`contacts|allowlist|denylist`) `:15`. Recipients são **explícitos** — a opção de privacidade só grava o atributo `status_setting` da stanza |
| status receipts (receber) | SIM | classificação de receipt de status `$CRATE/src/receipt.rs:95` (`address_receipt`, branch `is_status_broadcast`); marcador `class="status"` `$CRATE/src/receipt.rs:256` |
| status receipts (emitir read/played) | SIM | `$CRATE/src/receipt.rs:1255` `mark_message_read`, `:1272` `mark_message_played`, `:1291` `mark_as_read`, `:1350` `mark_as_played` |
| status reação (enviar) | SIM | `$CRATE/src/features/reaction.rs:23` `Client::send_reaction` (preenche `participant` para status), `:59` `send_reaction_raw` |
| desembrulho ephemeral/viewOnce pela lib | SIM (helpers) | `MessageExt::get_base_message` `$CRATE/wacore/src/proto_helpers.rs:333` desce todos os wrappers (lista em `:8` — `ephemeral_message`, `view_once_message`, `_v2`, `_v2_extension`, …); `is_ephemeral`/`is_view_once` logo depois (`:369` aprox.); re-exportado como `whatsapp_rust::MessageExt` `$CRATE/src/lib.rs:737`. Uso interno: `unwrap_message` `$CRATE/wacore/src/send/classify.rs:100` |
| fonte do timer ephemeral | SIM (no proto) | `MessageContextInfo.ephemeralExpirationTimestamp` `$CRATE/waproto/src/whatsapp.proto:7292` (field 80); o wrapper `ephemeralMessage` (`:2991`) é `FutureProofMessage` — o timer **não** está no wrapper |
| poll `vote_raw` / `decrypt_vote` | SIM | `$CRATE/src/features/polls.rs:211` `vote_raw`, `:249` `decrypt_vote`, `:295` `decrypt_vote_raw` |
| event `respond_raw` | SIM | `$CRATE/src/features/events.rs:149` `respond_raw`; decifrar resposta: `decrypt_event_response_with_secret` `$CRATE/wacore/src/event.rs:54` (puro, síncrono, recebe o secret) |
| `FavoriteStickerUpdate` | SIM (só recepção) | struct `$CRATE/wacore/src/types/events.rs:2982`, variante `Event::FavoriteStickerUpdate` `:1281`, despachado em `$CRATE/src/features/stickers.rs:75`. Nenhum setter público de "favoritar" (query `pub fn.*favorite` = 0) |
| forward de mídia (relay CDN) | SIM | `$CRATE/src/send/mod.rs:1687` `forward_message`; doc `:1685` "Existing media is relayed from the same CDN blob rather than re-uploaded"; preparo `$CRATE/wacore/src/proto_helpers.rs:494` `prepare_for_forward` (desembrulha via `get_base_message`) |
| pin de mensagem | SIM | `$CRATE/src/send/actions.rs:69` `pin_message`, `:84` `unpin_message`, raw `:188`/`:205`, com `PinDuration`. (Pin de **chat** é separado: `$CRATE/src/features/chat_actions.rs:585`) |
| scheduled send | NÃO | nenhum `send_scheduled*` (query = 0). Só o metadado de recepção `scheduledMessageMetadata` `$CRATE/waproto/src/whatsapp.proto:7293` e flags de abprops `$CRATE/wacore/src/iq/abprops.rs:11059`. `scheduledCallCreationMessage` (`whatsapp.proto:3010`) é chamada agendada, não mensagem |
| `GuardedLabels` | NÃO (o nome) | query `GuardedLabels` na crate inteira = 0. Mas a fachada de labels **existe**: `$CRATE/src/features/labels.rs:287` `create_label`, `:351` `add_chat_label`, `:381` `add_message_label` |

## Queries registradas (ausências)

Todas com `grep -rn` sobre `$CRATE/src $CRATE/wacore/src $CRATE/waproto/src`:

- `send_contact|send_product|send_order|send_payment` como método público:
  0 hits como fachada (só campos de proto e classificação).
- `GuardedLabels`: 0 hits.
- `send_scheduled`: 0 hits.
- `pub async fn.*favorite|pub fn.*favorite` em stickers/client: 0 hits.
- Builders de mídia existentes (só estes): `image_message`
  `$CRATE/src/media.rs:215`, `video_message:242`, `document_message:271`,
  `audio_message:304`. Não há builder para contact/product/order/payment —
  quem envia monta o `wa::Message` na mão.

## Conclusões decisivas (por decisão do plano de execução)

1. **D4 (privacidade):** categorias reais são as 9 acima. `messages` e
   `calladd` existem como categoria, mas seus valores válidos **não incluem
   `contact_blacklist`** — oferecer blacklist nesses combos grava valor que o
   servidor ignora (exatamente o que D4 proíbe). About e Status são **uma**
   categoria na crate (`status`); a UI mostra a linha única. `Other(String)`
   preserva categoria desconhecida do servidor em vez de descartar.
2. **Voip (W6/T31–T32):** place/accept/video-plane/screen-share têm
   assinatura completa na feature já ligada — sem bump. O que falta é do
   app: `AudioSource/Sink` e `VideoSource/Sink` (captura/encode de mídia),
   não sinalização.
3. **Desembrulho (W2/T11):** a lib já desembrulha para classificar/enviar e
   expõe `get_base_message()`/`is_view_once()` — T11 vira "mapear com os
   helpers + ler `ephemeralExpirationTimestamp`", não portar materialize.
   Atenção: `forward_message` desembrulha **sem** guarda — a recusa a
   forwardar view-once continua sendo regra do app (T20).
4. **Poll/event (W5/T26):** `vote_raw`/`respond_raw`/`decrypt_vote`/
   `decrypt_event_response_with_secret` existem com secret explícito —
   tarefas desbloqueadas como escritas.
5. **Scheduling:** envio de mensagem agendada **não existe** na v0.8.0
   (só metadado de recepção). Fica como item de matriz bloqueado por
   ausência provada (plano de execução §Success Criteria) ou bump futuro
   de crate — nunca contorno na UI. Labels, ao contrário, existem hoje.

## Não provado aqui (fica para as tarefas)

- Comportamento ao vivo de voip/screen-share e de captura de tela (portal)
  — só assinatura provada; E2E é do live-smoke (W6/W17).
- Se o servidor aceita na prática os valores restritos de
  `messages`/`calladd` — a crate os restringe em `is_valid_value`, mas
  aceite real só com pareamento (T28/tools de verificação).
- Campos exatos do `wa::Message` para montar contact/product/order na mão
  (proto lido por cima; montagem é trabalho de T27/send).
