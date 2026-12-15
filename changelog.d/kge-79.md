## Added

### en
- `kget --via-daemon --at "HH:MM"` hands the schedule to the daemon instead of waiting in the terminal, so closing it
  no longer loses the download. It still follows the job to the end with the same exit codes; the first Ctrl+C stops
  following and leaves the job scheduled (`kget queue list`, `kget queue cancel <id>`).
- `kget --at` without `--via-daemon` still waits in the terminal; when a daemon is running, it prints a hint to add
  `--via-daemon`.
- The terminal UI (`kget tui`) shows a scheduled job as `scheduled`, with its start time in the list and the details.
- **kget-ffi:** `JobSnapshot` has `scheduled_at`, so native apps can show when a queued job starts.

### pt-BR
- `kget --via-daemon --at "HH:MM"` entrega o agendamento ao daemon em vez de esperar no terminal, então fechá-lo não
  perde mais o download. Ele continua acompanhando o job até o fim, com os mesmos códigos de saída; o primeiro Ctrl+C
  para de acompanhar e deixa o job agendado (`kget queue list`, `kget queue cancel <id>`).
- `kget --at` sem `--via-daemon` continua esperando no terminal; quando há um daemon rodando, mostra uma dica para
  usar `--via-daemon`.
- A interface de terminal (`kget tui`) mostra um job agendado como `scheduled`, com a hora de início na lista e nos
  detalhes.
- **kget-ffi:** `JobSnapshot` tem `scheduled_at`, então os apps nativos podem mostrar quando um job da fila começa.

### es
- `kget --via-daemon --at "HH:MM"` entrega la programación al daemon en lugar de esperar en la terminal, así que
  cerrarla ya no pierde la descarga. Sigue el job hasta el final con los mismos códigos de salida; el primer Ctrl+C
  deja de seguirlo y el job queda programado (`kget queue list`, `kget queue cancel <id>`).
- `kget --at` sin `--via-daemon` sigue esperando en la terminal; cuando hay un daemon en marcha, muestra una
  sugerencia para usar `--via-daemon`.
- La interfaz de terminal (`kget tui`) muestra un job programado como `scheduled`, con su hora de inicio en la lista
  y en los detalles.
- **kget-ffi:** `JobSnapshot` tiene `scheduled_at`, así que las apps nativas pueden mostrar cuándo empieza un job de
  la cola.
