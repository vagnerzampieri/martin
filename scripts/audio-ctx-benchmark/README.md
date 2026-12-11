# audio_ctx benchmark

Mede quanto o ditado global ganha em tempo e perde em precisão ao dimensionar a janela do Whisper ao tamanho do clipe (issue #21). O texto de referência vem de frases do Common Voice em português (licença CC0), lidas por pessoas reais.

```bash
python3 -I scripts/audio-ctx-benchmark/fetch_common_voice.py /tmp/cv-a 0 2400 4800 7200
cd src-tauri && CV_DIR=/tmp/cv-a OUT=/tmp/cv-a.tsv \
  cargo test --release --lib audio_ctx_benchmark -- --ignored
python3 -I ../scripts/audio-ctx-benchmark/wer.py /tmp/cv-a.tsv
```

O teste usa o modelo `ggml-small` instalado pelo app e roda cada frase pelos dois caminhos, alternando a ordem: `transcribe_samples` (janela cheia) e `transcribe_dictation_clip` (janela dimensionada). O WER ignora maiúsculas e pontuação.

## Resultado de 2026-12-11

Foram dois conjuntos de 120 frases, A (offsets 0, 2400, 4800, 7200) e B (1200, 3600, 6000, 8400), com 74 vozes no total.

| | Janela cheia | Janela dimensionada |
|---|---|---|
| WER, conjunto A (822 palavras) | 21,05% | 21,17% |
| WER, conjunto B (805 palavras) | 16,27% | 16,65% |
| WER, os dois | 18,68% | 18,93% |
| Tempo mediano por frase | 2,7 s | 0,9 s |

A diferença de +0,25 ponto fica dentro do ruído: o intervalo de 95% vai de −1,3 a +1,9 ponto, e 28 frases melhoraram, 31 pioraram e 181 saíram iguais. O WER alto nos dois lados vem de frases do Common Voice com listas de nomes próprios, que não são o caso típico de um ditado.
