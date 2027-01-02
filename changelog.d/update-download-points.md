## Fixed

### en
- **Clearer failures when `kget update` cannot download:** a download that stops halfway says so, instead of "error
  decoding response body", and the list of hashes has the same limit for slow connections as the files. With `--jsonl`,
  `retryable` is now `true` when trying again later may work (network, HTTP 408, 429 and 5xx).

### pt-BR
- **Falhas mais claras quando o `kget update` não consegue baixar:** um download que para no meio diz isso, em vez de
  "error decoding response body", e a lista de hashes tem o mesmo limite dos arquivos para conexões lentas. Com
  `--jsonl`, `retryable` agora é `true` quando tentar mais tarde pode funcionar (rede, HTTP 408, 429 e 5xx).

### es
- **Fallos más claros cuando `kget update` no puede descargar:** una descarga que se detiene a medias lo dice, en lugar
  de "error decoding response body", y la lista de hashes tiene el mismo límite que los archivos para conexiones lentas.
  Con `--jsonl`, `retryable` ahora es `true` cuando intentarlo más tarde puede funcionar (red, HTTP 408, 429 y 5xx).
