## Added

### en
- **Scheduled downloads in the daemon queue:** `kget queue add <url> --at "HH:MM"` (the next time the clock shows it)
  or `--at "2026-12-20 03:00"` (local time). The daemon keeps the job and starts it at that time, even after the
  terminal is closed. The time survives a daemon restart and the job never starts early. Cancel the job before its time
  and it never starts. `kget queue list` shows scheduled jobs as `scheduled` with their start time.
- A full date in the past is rejected. When a scheduled time passes while the daemon is stopped, the job starts as soon
  as the daemon starts again.
- **Daemon protocol:** `submit` accepts `scheduled_at` (Unix seconds) and every job snapshot has a `scheduled_at`
  field (`null` when not scheduled). A waiting job is still in the `queued` state, so existing clients keep working.
  `submit` rejects a time more than 60 seconds in the past or more than a year ahead. A daemon from an older KGet that
  is still running after an upgrade cannot schedule; `kget queue add --at` then says to restart it.
- **MCP:** the `download` tool accepts `start_at` (`HH:MM`, `YYYY-MM-DD HH:MM` or RFC 3339) and job results include
  `scheduled_at`. Scheduling needs the daemon: without one, `start_at` is refused, because the schedule would be lost
  when the session ends.

### pt-BR
- **Downloads agendados na fila do daemon:** `kget queue add <url> --at "HH:MM"` (a próxima vez que o relógio marcar
  esse horário) ou `--at "2026-12-20 03:00"` (horário local). O daemon guarda o job e o inicia nesse horário, mesmo
  com o terminal fechado. O horário sobrevive a um reinício do daemon e o job nunca começa antes da hora. Se você
  cancelar o job antes do horário, ele nunca começa. `kget queue list` mostra os jobs agendados como `scheduled`, com
  o horário de início.
- Uma data completa no passado é recusada. Quando o horário agendado passa com o daemon parado, o job começa assim que
  o daemon volta.
- **Protocolo do daemon:** `submit` aceita `scheduled_at` (segundos Unix) e todo snapshot de job tem o campo
  `scheduled_at` (`null` quando não agendado). Um job à espera continua no estado `queued`, então os clientes
  existentes continuam funcionando. `submit` recusa um horário mais de 60 segundos no passado ou mais de um ano à
  frente.
- **MCP:** a ferramenta `download` aceita `start_at` (`HH:MM`, `YYYY-MM-DD HH:MM` ou RFC 3339) e os resultados de job
  incluem `scheduled_at`. O agendamento precisa do daemon: sem ele, `start_at` é recusado, porque o agendamento se
  perderia quando a sessão terminasse.

### es
- **Descargas programadas en la cola del daemon:** `kget queue add <url> --at "HH:MM"` (la próxima vez que el reloj
  marque esa hora) o `--at "2026-12-20 03:00"` (hora local). El daemon guarda el trabajo y lo inicia a esa hora,
  incluso con la terminal cerrada. La hora sobrevive a un reinicio del daemon y el trabajo nunca empieza antes de
  tiempo. Si cancelas el trabajo antes de la hora, nunca empieza. `kget queue list` muestra los trabajos programados
  como `scheduled`, con su hora de inicio.
- Una fecha completa en el pasado se rechaza. Cuando la hora programada pasa con el daemon detenido, el trabajo empieza
  en cuanto el daemon vuelve a arrancar.
- **Protocolo del daemon:** `submit` acepta `scheduled_at` (segundos Unix) y cada snapshot de trabajo tiene el campo
  `scheduled_at` (`null` si no está programado). Un trabajo en espera sigue en el estado `queued`, así que los clientes
  existentes siguen funcionando. `submit` rechaza una hora más de 60 segundos en el pasado o más de un año por delante.
- **MCP:** la herramienta `download` acepta `start_at` (`HH:MM`, `YYYY-MM-DD HH:MM` o RFC 3339) y los resultados de
  trabajo incluyen `scheduled_at`. La programación necesita el daemon: sin él, `start_at` se rechaza, porque la
  programación se perdería al terminar la sesión.
