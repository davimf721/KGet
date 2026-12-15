## Added

### en
- **JSONL for daemon downloads:** `kget --via-daemon --jsonl` (with or without `--at`) now prints the download
  events (`started`, `progress`, `saved`, `completed`, `error`, ...) in the same shape as a local download, plus two
  new events: `queued` (first line, with the daemon `job_id` and `scheduled_at`) and `detached` (last line when Ctrl+C
  stops following, with the job's `state`). Before, it printed nothing. The protocol stays `"v":1`.

### pt-BR
- **JSONL para downloads pelo daemon:** `kget --via-daemon --jsonl` (com ou sem `--at`) agora imprime os eventos do
  download (`started`, `progress`, `saved`, `completed`, `error`, ...) no mesmo formato de um download local, mais
  dois eventos novos: `queued` (primeira linha, com o `job_id` do daemon e o `scheduled_at`) e `detached` (última
  linha quando o Ctrl+C para de acompanhar, com o `state` do job). Antes, não imprimia nada. O protocolo continua
  `"v":1`.

### es
- **JSONL para descargas por el daemon:** `kget --via-daemon --jsonl` (con o sin `--at`) ahora imprime los eventos
  de la descarga (`started`, `progress`, `saved`, `completed`, `error`, ...) con el mismo formato que una descarga
  local, más dos eventos nuevos: `queued` (primera línea, con el `job_id` del daemon y el `scheduled_at`) y
  `detached` (última línea cuando Ctrl+C deja de seguirla, con el `state` del job). Antes, no imprimía nada. El
  protocolo sigue siendo `"v":1`.
