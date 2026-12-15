## Added

### en
- **Desktop app uses the daemon's queue:** when `kget daemon` is running, the desktop app sends its downloads there,
  so they go on after the window and the app close, and they are back in the list when the app opens again (also
  downloads added with `kget queue add`). Without a daemon the app runs downloads itself, as before. The sidebar says
  which one is in use, and the app warns when the chosen folder is outside the daemon's download folder.
- **Scheduled downloads in the desktop app:** the "Start" field takes `03:00` (the next time the clock shows it) or a
  date and time; the card shows when the download starts. Resume and Retry keep that time. With a daemon the time
  survives a restart.
- **Bandwidth in the desktop app:** the sidebar shows the limit in force, its time-of-day profile and when it changes,
  and a "Metered network" switch (saved by the daemon; without one it lasts while the app runs).

### pt-BR
- **App de desktop usa a fila do daemon:** quando o `kget daemon` está rodando, o app de desktop manda os downloads
  para ele, então eles continuam depois que a janela e o app fecham, e voltam à lista quando o app abre de novo
  (também os adicionados com `kget queue add`). Sem daemon, o app roda os downloads ele mesmo, como antes. A barra
  lateral diz qual está em uso, e o app avisa quando a pasta escolhida fica fora da pasta de downloads do daemon.
- **Downloads agendados no app de desktop:** o campo "Start" aceita `03:00` (a próxima vez que o relógio marcar esse
  horário) ou uma data e hora; o card mostra quando o download começa. Resume e Retry mantêm esse horário. Com
  daemon, o horário sobrevive a um reinício.
- **Banda no app de desktop:** a barra lateral mostra o limite em vigor, o perfil de horário e quando ele muda, e um
  botão "Metered network" (o daemon salva; sem daemon vale enquanto o app estiver aberto).

### es
- **La app de escritorio usa la cola del daemon:** cuando `kget daemon` está en marcha, la app de escritorio envía sus
  descargas allí, así que siguen después de cerrar la ventana y la app, y vuelven a la lista al abrir la app otra vez
  (también las añadidas con `kget queue add`). Sin daemon, la app ejecuta las descargas ella misma, como antes. La
  barra lateral dice cuál se usa, y la app avisa cuando la carpeta elegida queda fuera de la carpeta del daemon.
- **Descargas programadas en la app de escritorio:** el campo "Start" acepta `03:00` (la próxima vez que el reloj
  marque esa hora) o una fecha y hora; la tarjeta muestra cuándo empieza la descarga. Resume y Retry conservan esa
  hora. Con daemon, la hora sobrevive a un reinicio.
- **Ancho de banda en la app de escritorio:** la barra lateral muestra el límite vigente, su perfil horario y cuándo
  cambia, y un interruptor "Metered network" (lo guarda el daemon; sin daemon dura mientras la app esté abierta).

## Changed

### en
- Commands that talk to the daemon (`kget queue ...`, the TUI, MCP and the desktop app) fail after 10 seconds when the
  daemon does not answer (stopped or frozen) instead of waiting forever. The desktop app then runs new downloads
  itself.

### pt-BR
- Os comandos que falam com o daemon (`kget queue ...`, a TUI, o MCP e o app de desktop) falham em 10 segundos quando
  o daemon não responde (parado ou congelado), em vez de esperar para sempre. O app de desktop passa então a rodar ele
  mesmo os downloads novos.

### es
- Los comandos que hablan con el daemon (`kget queue ...`, la TUI, MCP y la app de escritorio) fallan a los 10
  segundos cuando el daemon no responde (detenido o congelado), en lugar de esperar para siempre. La app de escritorio
  pasa entonces a ejecutar ella misma las descargas nuevas.

## Developer

### en
- New `kget::source` module: the `JobSource` trait with `LocalSource` (a `JobManager` in this process) and
  `DaemonSource` (the daemon's queue), moved from the terminal UI so the desktop app and future frontends share it.
  It adds `submit_at`, `get`, `bandwidth`, `set_metered`, `download_dir`, `is_daemon`, `is_connected` and
  `connect_or_local`.
- **Breaking for library users of `kget::app`:** `DownloadCommand` and `WorkerToGuiMessage` are now
  `#[non_exhaustive]`, so a `match` needs a `_` arm (later additions will not break it again).
  `DownloadCommand::Start` has a `scheduled_at` field. New commands: `Resume`, `Remove`, `SetMetered`. New messages:
  `Queued`, `Started`, `Attached`, `Removed`, `Forgotten`, `Backend`, `Bandwidth`, `Notice`.
  `WorkerToGuiMessage::job_id()` returns `None` for messages about the app; `id()` returns 0 for them. A finished job
  stays in the queue until the frontend sends `Remove`.
- `DaemonClient` gives up on a request after 10 seconds (`with_timeout` changes it; `wait` adds its own timeout) with
  the new client-side error code `codes::TIMEOUT`. The event stream has no timeout.

### pt-BR
- Novo módulo `kget::source`: o trait `JobSource` com `LocalSource` (um `JobManager` neste processo) e
  `DaemonSource` (a fila do daemon), movido da interface de terminal para que o app de desktop e frontends futuros o
  compartilhem. Acrescenta `submit_at`, `get`, `bandwidth`, `set_metered`, `download_dir`, `is_daemon`,
  `is_connected` e `connect_or_local`.
- **Mudança incompatível para quem usa `kget::app` como biblioteca:** `DownloadCommand` e `WorkerToGuiMessage`
  passam a ser `#[non_exhaustive]`, então um `match` precisa de um braço `_` (o que for adicionado depois não quebra
  de novo). `DownloadCommand::Start` tem o campo `scheduled_at`. Comandos novos: `Resume`, `Remove`, `SetMetered`.
  Mensagens novas: `Queued`, `Started`, `Attached`, `Removed`, `Forgotten`, `Backend`, `Bandwidth`, `Notice`.
  `WorkerToGuiMessage::job_id()` retorna `None` para mensagens sobre o app; `id()` retorna 0 para elas. Um job
  terminado fica na fila até o frontend mandar `Remove`.
- O `DaemonClient` desiste de um pedido em 10 segundos (`with_timeout` muda isso; `wait` soma o próprio prazo) com o
  novo código de erro do cliente `codes::TIMEOUT`. O fluxo de eventos não tem prazo.

### es
- Nuevo módulo `kget::source`: el trait `JobSource` con `LocalSource` (un `JobManager` en este proceso) y
  `DaemonSource` (la cola del daemon), movido desde la interfaz de terminal para que la app de escritorio y futuros
  frontends lo compartan. Añade `submit_at`, `get`, `bandwidth`, `set_metered`, `download_dir`, `is_daemon`,
  `is_connected` y `connect_or_local`.
- **Cambio incompatible para quien usa `kget::app` como biblioteca:** `DownloadCommand` y `WorkerToGuiMessage` pasan
  a ser `#[non_exhaustive]`, así que un `match` necesita un brazo `_` (lo que se añada después ya no lo romperá).
  `DownloadCommand::Start` tiene el campo `scheduled_at`. Comandos nuevos: `Resume`, `Remove`, `SetMetered`. Mensajes
  nuevos: `Queued`, `Started`, `Attached`, `Removed`, `Forgotten`, `Backend`, `Bandwidth`, `Notice`.
  `WorkerToGuiMessage::job_id()` devuelve `None` para los mensajes sobre la app; `id()` devuelve 0 para ellos. Un
  trabajo terminado sigue en la cola hasta que el frontend envía `Remove`.
- `DaemonClient` abandona una petición a los 10 segundos (`with_timeout` lo cambia; `wait` suma su propio plazo) con
  el nuevo código de error del cliente `codes::TIMEOUT`. El flujo de eventos no tiene plazo.
