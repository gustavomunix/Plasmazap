# Plano de execução — features do WhatsNative no Plasmazap (decisões tomadas)

Base: `docs/labs/analise-whatsnative-completa.md` (matriz ~340 recursos) e o
anexo de tarefas `docs/superpowers/plans/2026-12-10-whatsnative-features.md`
(T01–T62, W0–W18). Este plano decide os 17 conflitos do §6 da análise e ordena
a execução; o detalhe Files/Change/Test/Commit de cada tarefa vive no anexo.

## Goal

Ter no Plasmazap todas as features de WhatsApp que a crate pinada
`whatsapp-rust` v0.8.0 (tag `v0.8.0`, feature `voip` já ligada — `Cargo.toml:32`)
suporta, seguindo os padrões de interface consolidados do WhatsNative, sem
regressão de segurança (SQLCipher + oo7 por conta) e com o gate do `AGENTS.md`
verde a cada onda.

## Success Criteria

- Matriz §4 da análise sem lacuna acionável: cada recurso está presente,
  ou explicitamente fora de escopo por decisão abaixo (D12), ou bloqueado por
  ausência provada na crate (spike S1, com `file:line` ou query registrada).
- Gate por onda: `cargo fmt --check`, `cargo build --locked`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test` e
  `./tests/smoke.sh` verdes dentro de `nix develop`.
- Nenhuma string visível sem `i18n()`; nenhum QML com cor hardcoded
  (`Kirigami.Theme`/`Kirigami.Units`).

## Decisões (rulings)

- **D1 — Monolito, não daemon.** Mantemos o actor Tokio em processo
  (`src/backend/actor.rs`/`session.rs`); cancelados framing/handshake/
  multi-cliente/`device_id` do desenho WN. O daemon do WN serve à GUI GPUI
  deles; para um app KDE único, IPC próprio é custo sem benefício. Custo se
  errado: crash do backend derruba a UI (mitigação existente: KCrash shim).
- **D2 — Multi-conta 1-viva sequencial.** Add/Switch/Remove sobre o registry
  atual (`src/backend/accounts.rs`, `accounts.json` + lock de instância), um
  `WaLink` ativo por vez, DB SQLCipher por conta retido. N-vivas (WN) exigiria
  refactor de `InstanceLock`+`active_db` global; fora. Nunca regredir para o
  DB único em claro do WN. Custo: não receber de duas contas ao mesmo tempo —
  aceitável num companion desktop.
- **D3 — Logout em dois contratos.** `LoggedOut` do servidor é
  não-destrutivo: retém histórico, mostra tela offline `logged_out` e
  re-parear restaura. Logout voluntário é wipe, só com confirmação explícita.
  Os testes atuais (`server_logged_out_wipes_account`,
  `logout_wipes_only_that_account`) são reescritos como o contrato novo —
  mudança de contrato, não regressão.
- **D4 — Privacidade só expõe o que a crate aceita.** O spike S1 lê os valores
  válidos de `PrivacyCategory` (`messages`, `calladd`, `blacklist`,
  About-vs-Status). Categoria sem suporte sai da UI ou fica desabilitada com
  explicação; nunca gravar valor que a crate ignora. Se a fusão About/Status
  for da crate, a UI mostra a linha única honestamente.
- **D5 — Audiência de Status = setting do servidor** (modelo WN/oficial);
  recipients explícitos só como override no composer. Visto marcado por
  mensagem (receipt), não por remetente.
- **D6 — Progresso de mídia honesto.** Downloads/uploads hoje são
  whole-buffer/one-shot (`src/backend/media.rs:341,354,458` — upload é
  one-shot na API da crate), logo o `% 0→100` atual é falso: a UI passa a
  indeterminada (spinner) já na onda de mídia. Percentual real só volta com
  chunk progress provado no spike S3 e implementado no transporte, junto do
  cancelamento.
- **D7 — Gravação com QtMultimedia.** `QMediaRecorder`/`QAudioInput`/
  `QCamera` (o `flake.nix` já traz `qt6.qtmultimedia` + `libopus`); serve PTT
  e PTV com uma stack só. O spike S2 só valida formato (16 kHz mono
  OGG/Opus, waveform64, dispositivos removíveis); `cpal`+libopus é fallback
  se o Qt falhar nesses critérios.
- **D8 — PTV em duas etapas.** Receber+tocar como vídeo entra na onda de
  mídia; gravar/enviar PTV só depois da infraestrutura de gravação/chamadas.
- **D9 — `played` exclui view-once.** Um emissor único de `played`; mensagens
  view-once nunca emitem `played` (guarda equivalente ao `played.rs` do WN).
- **D10 — Typing/presença/menção numa struct só:**
  `{sender, name, kind: Text|Audio, expires}` + flag `is_mention`, com origem
  no `translate.rs` e TTL aplicado no consumo (lista, timeline, notificação
  leem a mesma struct — nada de três implementações).
- **D11 — Desktop-first.** Sem bottom-bar nem layout mobile nesta rodada;
  mantém-se a largura mínima atual e o rail compacto existente. Breakpoints
  novos só com demanda real de produto.
- **D12 — Backup de companion fora de escopo.** Backup é feature do aparelho
  primário (Drive/iCloud); inventar backup local de sessão companion está
  rejeitado, não adiado.
- **D13 — Store sequencial, migração única.** Uma migração V7 por vez
  (receipts `MIN(ts)`, `offline_receipts`, `arrival_id`, `played` pendente,
  FTS) e writer único: eliminar a `CachedConn` escritora antes de qualquer
  migração de escrita. Nada em paralelo dentro de `src/store/*`.
- **D14 — Arquivadas sem vazamento antes da onda de lista.** Corrigir o
  vazamento de arquivadas (§4.1 da análise) muda a semântica do grupo More;
  o desenho entra na onda de lista, não depois.
- **D15 — Base de execução.** Primeiro: merge de
  `feat/2026-12-10-labs-patterns-wave1` na `main` e commit deste plano + do
  anexo. Cada onda executa numa branch própria a partir da `main`, um dono
  de arquivo por vez (regra do anexo), commits atômicos por tarefa.

## Approach

Spikes primeiro (S1 crate, S2 gravação, S3 progresso) porque 12 das 17
decisões dependem de assinaturas reais da crate; todo o resto já está
decidido acima e não espera spike. Depois as ondas do anexo na ordem
W1→W18 (store → intake → protocolo → envio → domínio → backends novos →
bridges → QML), que já respeitam dependência e partição por arquivo. O
`ReadyPage.qml` (791 linhas, gargalo) tem dono único e sequência explícita —
nunca duas frentes nele ao mesmo tempo.

## Steps

0. **Base (D15):** merge da wave1 na `main`; commit dos dois planos.
   Validação: gate completo na `main`.
1. **Spikes (anexo T02–T04, docs em `docs/superpowers/specs/`):** S1 tabela
   existe/não-existe da crate com `file:line`; S2 protótipo descartável de
   gravação 3 s provando formato+waveform; S3 leitura do trait de
   download/upload provando chunk vs whole-buffer + abort. Saída de cada
   spike fecha as condicionais de D4/D6/D7; item inexistente na crate vira
   decisão de bump de versão ou sai da matriz com registro.
2. **W1 Store (T05–T09)** — D13/D9: migração V7 em passos sequenciais,
   watermark+ids antes de qualquer soma de unread (badge certo depende
   disso), FTS por último (depende de `arrival_id` estável).
3. **W2 Intake (T10–T14)** — D10/D8: struct typing única com TTL,
   desembrulho ephemeral/viewOnce com fonte do timer, metadados voz/PTV/GIF,
   flags de menção/played, tipos especiais display-only.
4. **W3 Protocolo (T15–T19)** — D3/D2: `LoggedOut` não-destrutivo + tela
   própria, reconnect manual, emissores typing-out/played/menção.
5. **W4 Envio (T20–T24)** — D6/D9: caption/quote completos, view-once
   enviável, forward de mídia sem degradar, progresso honesto + cancel,
   sweep de pending órfão.
6. **W5 Domínio (T25–T30)** — D4/D5: voto/RSVP/criar enquete-evento,
   vCard completo, privacidade com re-leitura pós-SET, grupos com dados
   reais para a GUI, contatos/perfil.
7. **W6 Backends novos (T31–T34)** — D7/D8: fachada voip sobre a feature já
   ligada, state machine de chamadas, gravação PTT/PTV.
8. **W7–W9 Bridges (T35–T40):** controller honesto (deadlines, offline),
   ChatListModel (filtros/badges por destino), MessageModel (pin, busca,
   player único), StatusModel/Notifier/CallsModel.
9. **W10–W16 QML (T41–T55)** — D11/D14: shell (presença viva, banner
   desconectado, atalhos), lista (chips, previews, arquivadas sem vazar),
   conversa/bolhas/composer (menções, emoji, PTT, pin), MediaViewer,
   onboarding/updates/info/settings reais.
10. **W17–W18 (T56–T62):** busca global + na conversa, UI de chamadas,
    i18n pt_BR com plurais, tema/a11y, chats trancados com auth real,
    harness QML/CI e cobertura dos buracos restantes.

## Validation Plan

- Por tarefa: o teste nomeado no anexo (RED antes, GREEN depois) + smoke da
  página tocada (`./tests/smoke.sh <pagina>`, exit 0 e `SMOKE: window shown`).
- Por onda: gate completo do `AGENTS.md` em `nix develop`
  (`cargo fmt --check`, build, clippy `-D warnings`, `cargo test`, smoke
  offscreen) rodado pelo orquestrador, não pelo agente executor.
- Contratos críticos com teste dedicado: logout retém vs apaga (D3), troca
  de conta sem vazamento cruzado (D2), view-once sem `played` (D9), unread
  por watermark (W1), status com audiência do servidor (D5).
- Verificação manual pendente (não automatizável): pareamento real e
  chamadas com o telefone secundário via `scripts/live-smoke.sh` ao fim de
  W3 e W6/W17.

## Risks / Open Questions

- S1 pode revelar buracos na crate v0.8.0 (screen-share, send
  contact/product, status receipts): cada buraco vira bump de versão da
  crate ou item fora da matriz — decisão registrada no doc do spike, nunca
  contorno silencioso na UI.
- Estimativas de W6/W17 (chamadas) são as menos firmes: dependem de S1+S2.
- Nenhuma pergunta de produto em aberto: D1–D15 fecham as decisões; o que
  resta é fato de crate, resolvido pelos spikes com evidência.
