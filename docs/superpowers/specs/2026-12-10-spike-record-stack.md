# Spike S2 (Task 3) — stack de gravação: QtMultimedia vs cpal+opus

Data: 2026-12-10. Branch: `feat/2026-12-10-whatsnative-w1`. Fecha a
condicional de **D7** (plano de execução) pelos critérios da Task 3 do
anexo: 16 kHz mono OGG/Opus <16 KB/s, waveform64, dispositivos
removíveis, permissões Plasma, sem travar a UI thread.

## Protótipo (descartável, fora da árvore)

`/tmp/spike-record-qt/` — `main.cpp` (QMediaRecorder 3 s + decode p/
waveform), `src2.cpp` (QAudioSource 16 kHz mono pull), `build/`,
`out.ogg`, `run2.log`. Compilado e rodado dentro de `nix develop`
(Qt 6.12.0 do `qt6.qtmultimedia` já no [flake.nix](../../../flake.nix:69)).

## O que rodou de verdade (hardware real, não headless simulado)

Dispositivos enumerados via `QMediaDevices::audioInputs()`:

```
audioInputs=2
 'Raptor Lake-P/U/H cAVS Digital Microphone' SR=48000 ch=2 default=1
 'Raptor Lake-P/U/H cAVS Stereo Microphone'  SR=48000 ch=2 default=0
```

### Caminho 1 — `QMediaRecorder` direto (Ogg/Opus)

Com `QT_MEDIA_BACKEND` default (FFmpeg) e o plugin path correto
(ver ressalva abaixo): `Ogg/Opus encodeSupported=1`, gravou 3 s reais:

- arquivo `out.ogg`: **21.085 bytes, 2,86 s, ~7,4 KB/s** (< 16 KB/s ✓)
- magic `OggS` + header `OpusHead`; `ffprobe`: `opus, 48000 Hz, mono`,
  bitrate ~59 kb/s
- **`setAudioSampleRate(16000)` foi ignorado pelo backend FFmpeg**:
  saída a 48 kHz (a taxa do dispositivo). O log do libopus ainda avisou
  "No bit rate set. Defaulting to 64000 bps" — `setAudioBitRate(24000)`
  também ignorado. O downmix para mono funcionou.
- decode pós-gravação (`QAudioDecoder` → 16 kHz mono Float):
  45.621 amostras; **waveform64 computado** (64 buckets de pico,
  hex de 128 chars no log — valores 0–3 porque não houve fala).

Sem o plugin path (binário em `/tmp`, fora do prefixo Qt):
`encodeSupported=0` e recorder morto ("Not available") nos backends
`ffmpeg` e `gstreamer`. O plugin existe no store
(`qtmultimedia-6.12.0/lib/qt-6/plugins/multimedia/libffmpegmediaplugin.so`);
um binário fora do closure do Qt não o descobre sozinho.

### Caminho 2 — `QAudioSource` (captura PCM)

```
device='Raptor Lake-P/U/H cAVS Digital Microphone' 16kMonoFloat supported=1
source format SR=16000 ch=1 fmt=Float
bytes=189672 samples=47418 seconds@16k=2,96 (em 3 s de parede)
```

O dispositivo anuncia 48 kHz/2ch, mas `QAudioSource` com formato
16 kHz mono Float é **suportado** (resample no backend PipeWire/ALSA) e
entregou 2,96 s de PCM mono em 3 s — leitura por `QIODevice` com timer
de 50 ms no protótipo; a forma callback tipada também existe na API
(headers 6.12: `QAudioSource::start(callback)`).

## Critérios × evidência

| Critério | QMediaRecorder direto | QAudioSource + encode |
|---|---|---|
| 16 kHz mono | mono ✓, **16 kHz ✗ (48 kHz)** | **16 kHz mono ✓ provado em HW real** |
| OGG/Opus | ✓ provado (`ffprobe`) | encode próprio (libopus) ou via `QAudioBufferInput` — ver decisão |
| <16 KB/s | ✓ 7,4 KB/s (64 kbps default) | ~24 kbps configurável no libopus ≈ 3 KB/s |
| waveform64 | só pós-decode (provado) | **ao vivo, do mesmo PCM** (trivial: buckets sobre os samples lidos) |
| dispositivos removíveis | `QMediaDevices::audioInputs()` + sinais de mudança (API 6.12) | idem — mesma enumeração provada |
| permissões Plasma | portal PipeWire via backend (não exercitado headless) | idem |
| UI thread | backend assíncrono; estado via sinais | pull/callback fora da thread de UI ou leitura não-bloqueante; protótipo usou timer |

## Decisão (fecha D7 com ajuste fino)

**Stack QtMultimedia, mas dividida por papel** — não `QMediaRecorder`
sozinho para PTT:

1. **PTT:** captura com `QAudioSource` em **16 kHz mono Float**
   (critério provado no protótipo) → waveform64 ao vivo do mesmo PCM →
   encode OGG/Opus com **libopus** (`pkgs.libopus` já no
   [flake.nix](../../../flake.nix:64), header `opus.h` presente no
   dev shell). Controle total de taxa/bitrate que o backend FFmpeg
   ignorou.
   - Alternativa a testar primeiro na T33, se quiser 100% Qt: empurrar o
     PCM para o recorder via `QAudioBufferInput::sendAudioBuffer`
     (API 6.8+, existente nos headers 6.12). **Não provado** que o
     backend honra a taxa do buffer de entrada — se honrar, dispensa o
     encode manual; se não, vale o libopus acima.
2. **PTV:** `QCamera` + `QMediaRecorder` na mesma
   `QMediaCaptureSession` (D8: só depois de T33). Taxa de áudio aqui
   não é critério.
3. **cpal fica fora:** o caminho Qt já atende aos critérios de captura
   prováveis; cpal+opus só volta se a T33 tropeçar em dispositivo real.

**Ressalva obrigatória de implementação:** garantir a descoberta do
plugin de backend multimídia no binário do produto (o protótipo fora do
prefixo Qt precisou de `QT_PLUGIN_PATH`; o app da árvore usa o closure
do Qt via cmake-package, mas isso precisa ser verificado no binário
montado — hoje nem playback via QML prova esse caminho para gravação).

## Não provado (explícito)

- `QAudioBufferInput` → recorder honrando 16 kHz (só leitura de header).
- PTV com câmera real (sem prova de câmera neste ambiente).
- Dispositivo removido a quente / troca de microfone no meio da gravação.
- Permissão do Plasma (portal) negada/concedida — ambiente de dev não
  exercitou o diálogo.
- Encode libopus OGG (container mux manual) — header/lib presentes;
  loop de encode é trabalho da T33.
