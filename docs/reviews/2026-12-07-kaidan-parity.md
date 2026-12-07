# Kaidan parity punchlist (auditoria 2026-12-07 — regra: ~100% Kaidan, NeoChat só na NavRail)

Fonte: workflow de auditoria (3 agentes + síntese). Estrutura base CONFIRMADA Kaidan; itens abaixo são chrome/fidelidade, nenhum bloqueante. Tamanhos: P=pequeno, M=médio, G=grande. (P2) = fase P2.

## ChatPage / mensagens
- PARITY MessageDelegate.qml:65 — bolha com cauda estilo MessageBackground (tailSize/showTail) + delimitadores isGroupBegin/End — G
- PARITY MessageDelegate.qml:73 — tinta da bolha própria alpha 0.25 → rightMessageBubbleColor alpha 0.1 — P
- PARITY MessageDelegate.qml:103 — timestamp+ticks para overlay metaInfo no canto da bolha com paddingText — M
- PARITY MessageDelegate.qml:83 — nome do remetente em Utils.userColor (não highlight chapado) — P
- PARITY MessageDelegate.qml:37 — avatar em início de grupo + espaçamentos isGroupBegin/End — M
- PARITY ChatPage.qml:121 — menu de contexto da mensagem (Reply/Quote/Forward/Copy/Edit/Mark/Remove/React); reply/edit hoje sem UI — G
- PARITY ChatPage.qml:126 — plumbing de reply prepareReply(senderJid, groupChatSenderId, senderName, msgId, messageBody) — M
- PARITY ChatPage.qml:130 — divisor "New" in-timeline + marcador read-up-to (hoje só botão-contador) — M
- PARITY ChatPage.qml:145 — pílula ItemDelegate + MessageCounter centralizada no lugar do RoundButton lateral — P
- PARITY ChatPage.qml:108 — ListView BottomToTop + section nextDate com delegate ChatInfo (hoje top-down com mapa manual) — G
- PARITY Composer.qml:50 — Controls.Pane + ShadowedRectangle, FormattedTextArea multilinha, placeholder ciente de criptografia, Return-to-send — G
- PARITY Composer.qml:24 — preview com ReferencedMessage embutido + IconButton cancelar — M
- PARITY ReferencedMessage.qml:40 — avatar + sender em userColor + fallbacks Media/Location + salto highlightShortly — M
- PARITY MessageDelegate.qml:45 — pílula de data estilo ChatInfo (ShadowedRectangle) — P
- PARITY ChatPage.qml:48 — cabeçalho navegável (avatar abre detalhes) + botões de chamada + busca — G
- PARITY MessageDelegate.qml:122 — reações Flow + MessageReaction*Buttons (P2) — M
- PARITY Composer.qml:42 — attach/voice com expansionArea + gravador (P2) — G

## Roster / lista
- PARITY ChatListPage.qml:26-32 — ListViewSearchField ligado à lista (setFilterFixedString + foco/back-stack) — M
- PARITY ChatListPage.qml:34-56 — filtros para toolbar Filter + diálogo RosterFilterArea — G
- PARITY ChatListPage.qml:83 — filtragem no modelo/proxy, não no delegate — M
- PARITY ChatListPage.qml:99-103 — remover rodapé InlineMessage E2E da coluna roster — P
- PARITY ChatDelegate.qml:10 — rebasar delegate no idiom ClickableItemDelegate — M
- PARITY ChatDelegate.qml:39-57 — AccountRelatedAvatar/Avatar com cache no lugar do círculo de iniciais — M
- PARITY ChatDelegate.qml:92-97 — preview lastMessage (Draft:/Me:/remetente, "No messages yet", elisão) no lugar da string kind — M
- PARITY ChatDelegate.qml:74-84 — slots Kaidan (ícone group-chat, Heading com peso, ícones muted/mention) no lugar de emojis — P
- PARITY ChatDelegate.qml:100-112 — MessageCounter (unread, muted-aware) + contador de marcadas — M
- PARITY ChatDelegate.qml:138-141 — remover TapHandler de botão direito; clique Kaidan + press-and-hold p/ contexto — P
- PARITY ChatDelegate.qml:17-26 — slots faltantes (accountJid/Name, flags, draft/own, sender, markedMessageCount, notificationRule, pinMode) — G
- PARITY ChatContextMenu.qml:1 — reescrever Kaidan-faithful (header declara idiom NeoChat fora da zona permitida; ações sem fio) — M

## Sidebar (única zona NeoChat — OK)
- NavRail/Main/ChatPage/ChatListPage: 7/7 matches, sem vazamento do rail para as páginas. Nada a fazer.

## Em aberto (olho humano / contrato backend)
- Se o ChatListModel expõe papéis estilo RosterModel ou o QML mantém slots provisórios.
- Profundidade da busca in-timeline; idiom de Menu/contexto no Kaidan RosterPage.
- Possível skew de versão do checkout labs/kaidan.
