# Spike S3 (Task 4) — progresso real de mídia: chunk vs spinner

Data: 2026-12-10. Branch: `feat/2026-12-10-whatsnative-w1`. Fecha a
condicional de **D6** (plano de execução). Crate pinada igual ao S1
(`$CRATE` = checkout v0.8.0 em `~/.local/share/cargo/git/checkouts/
whatsapp-rust-6e26428647c827f3/f326af6/`).

## Resposta curta

A premissa de D6 ("download/upload são whole-buffer/one-shot, chunk
não existe") está **parcialmente errada** para a v0.8.0: existem
`download_to_writer` e `upload_stream` com streaming real — mas
**nenhum callback de progresso** na API pública. O progresso é
*derivável* contando bytes no writer/reader do chamador. E o
cancelamento existe só do lado do download (coopertativo, via drop).

## Evidência

### Download

- Whole-buffer: `Client::download(...) -> Result<Vec<u8>>`
  `$CRATE/src/download.rs:1284`. É o que nosso backend usa hoje
  ([media.rs](../../../src/backend/media.rs:341) emite 0% e depois o
  total — o "% falso" que D6 manda matar).
- Streaming para writer do chamador: `Client::download_to_writer`
  `$CRATE/src/download.rs:1454` (e `MediaDownloader::download_to_writer`
  `:1225`). O destino é um `DownloadWriter`
  (`$CRATE/wacore/src/download.rs:623`: `Write + Seek + truncate`),
  escrito em chunks de plaintext conforme decrypta — **com adaptador
  HTTP streaming** (`supports_streaming` `$CRATE/wacore/src/net.rs:522`;
  o ureq do pin retorna `true`,
  `$CRATE/http_clients/ureq-client/src/lib.rs:335`). Sem streaming, a
  resposta é bufferizada inteira e escrita de uma vez (doc em
  `$CRATE/src/download.rs:1420` aprox.). Leitura típica ~8 KB/decrypt
  chunk (comentário de teste `$CRATE/src/download.rs:5022`).
- **Progresso derivável:** envolver o writer contando bytes escritos e
  dividir pelo tamanho declarado (`Downloadable::file_length()`).
  Não há parâmetro `on_progress`/callback em `download*`,
  `DownloadLimits` ou no trait HTTP (query `on_progress|progress.*callback`
  em `download.rs/upload.rs/http.rs` = 0; o único "progress" em
  `upload.rs` é o resume-check, `:74`).
- **Abort:** cancelar = dropar o future. `CancelDownloadOnDrop`
  (`$CRATE/src/download.rs:1090`) marca o budget no drop;
  `DownloadBudget::cancel` `$CRATE/src/download/budget.rs:128` age "no
  próximo checkpoint de I/O" (doc `:16`: "Dropping the future stops
  active streaming processing… cannot interrupt a blocked
  adapter/writer call"). O budget é `pub(super)` — **não há token de
  cancel público**; o chamador aborta a própria task. Com limites
  ilimitados o estado de cancelamento nem é criado
  (`budget.rs:112` aprox. — `state` só quando bounded ou no caminho
  `cancellable()`); nosso código já passa `DownloadLimits::new(cap, cap)`
  limitado, então o cancel-on-drop vale para nós.
- Segurança do sink em cancel/falha: writer é esvaziado (truncate 0 +
  rewind) nas tentativas e só publica após MAC ok; em cancelamento
  externo o chamador não deve ler o sink antes do sucesso
  (`$CRATE/src/download.rs:1432` aprox.).

### Upload

- One-shot: `Client::upload(data: Vec<u8>, ...)`
  `$CRATE/src/upload.rs:482` — cifra o buffer inteiro em memória
  (blocking encrypt) e envia. É o que usamos hoje; o comentário em
  [media.rs](../../../src/backend/media.rs:458) ("one-shot") descreve
  *este* método, não a crate inteira.
- Streaming: `Client::upload_stream(source, info, media_type)`
  `$CRATE/src/upload.rs:554`, onde `source: UploadSource`
  (`$CRATE/wacore/src/upload.rs:512`): `reader_from(offset)` (`:521`)
  devolve o `Read` que o adaptador HTTP consome em thread blocking
  via `execute_upload` (`$CRATE/wacore/src/net.rs:566`; ureq suporta,
  `lib.rs:373` do ureq-client). **Progresso derivável** embrulhando o
  reader retornado por `reader_from` e contando bytes lidos; o total
  é `source.len()`. `UploadOptions` (`upload.rs:443`) só tem
  `media_key`/`streaming_sidecar` — nenhum callback.
- Preço do streaming: quem chama cifra antes
  (`encrypt_media_streaming` em `wacore::upload`, citado no doc de
  `upload.rs:554` aprox.) — progresso *da cifragem* não é exposto.
- **Abort:** nenhum token; dropar a task não interrompe o
  `execute_upload` blocking no meio do envio. O que existe é
  **resume**: acima de 5 MiB a crate consulta o servidor
  (`parse_upload_progress` `$CRATE/src/upload.rs:74`, com campo
  `resume`) e retoma do offset — retry continua de onde parou, não
  recomeça.

## Conclusão alinhada a D6 (com correção de premissa)

1. **Imediato (onda de mídia): indeterminado.** Até a T23 trocar nosso
   transporte, a UI fica em spinner — o espírito de D6 está certo e o
   "% 0→100" atual sai. Não é "a crate não expõe chunk": é "nós ainda
   não ligamos o caminho chunked".
2. **T23 pode entregar % real nas duas direções** com o que a crate já
   expõe, sem bump:
   - download: `download_to_writer` + writer contador sobre arquivo
     temporário (casa com o fluxo de cache cifrado que já temos);
   - upload: `upload_stream` + `UploadSource` contador sobre arquivo
     temporário já cifrado com `encrypt_media_streaming`;
   - % só quando o total é conhecido (download sem `file_length` →
     indeterminado).
3. **Cancelamento honesto:** download = abortar a task (para no
   próximo checkpoint de I/O; nunca afirmar "cancelado" com o sink no
   ar). Upload = sem interrupt no meio do envio; o cancelamento real
   é "retry via resume", e a UI deve dizer isso, não fingir abort.
4. Nenhum chunk progress "de fábrica" (callback) existe nos dois
   sentidos — quem prometer % sem contar bytes no writer/reader está
   inventando.

## Não provado (explícito)

- Granularidade real dos `write()` do writer com o ureq em arquivo
  grande (leitura de código + teste de 8 KB; sem download real aqui).
- Se `supports_async_streaming` muda a granularidade (não usado pelo
  ureq pinado).
- Comportamento do abort em download bounded vs ilimitado com arquivo
  real (só leitura de `budget.rs`).
