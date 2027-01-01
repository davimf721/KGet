## Added

### en
- **The time a torrent waits without data, in more places:** `kget queue add --torrent-stall-timeout <duration>`
  sets it for one job of the daemon, and `--via-daemon` now passes the option on (it was refused). The daemon's
  `submit` takes `torrent_stall_timeout_secs`, and so does the `download` tool of the MCP server. To choose it once
  for every torrent, set `"stall_timeout_secs"` (seconds) in the `torrent` section of `config.json`. The job's own
  time comes first, then `KGET_TORRENT_STALL_TIMEOUT`, then the configuration. `0` still waits forever, and without
  any of them the time is 10 minutes for a torrent that has nothing and 60 for one that has some data.

### pt-BR
- **O tempo que um torrent espera sem dados, em mais lugares:** `kget queue add --torrent-stall-timeout <duração>`
  define esse tempo para um job do serviço, e `--via-daemon` agora repassa a opção (antes era recusada). O `submit`
  do serviço aceita `torrent_stall_timeout_secs`, e a ferramenta `download` do servidor MCP também. Para escolher uma
  vez para todo torrent, defina `"stall_timeout_secs"` (segundos) na seção `torrent` do `config.json`. O tempo do
  próprio job vem primeiro, depois `KGET_TORRENT_STALL_TIMEOUT`, depois a configuração. `0` continua esperando para
  sempre, e sem nenhum deles o tempo é de 10 minutos para um torrent que não tem nada e 60 para um que já tem dados.

### es
- **El tiempo que un torrent espera sin datos, en más lugares:** `kget queue add --torrent-stall-timeout <duración>`
  lo define para un job del servicio, y `--via-daemon` ahora pasa la opción (antes se rechazaba). El `submit` del
  servicio acepta `torrent_stall_timeout_secs`, y la herramienta `download` del servidor MCP también. Para elegirlo
  una vez para todo torrent, define `"stall_timeout_secs"` (segundos) en la sección `torrent` de `config.json`. El
  tiempo del propio job va primero, luego `KGET_TORRENT_STALL_TIMEOUT`, luego la configuración. `0` sigue esperando
  para siempre, y sin ninguno el tiempo es de 10 minutos para un torrent que no tiene nada y 60 para uno con datos.

## Upgrade notes

### en
- **Library (breaking):** three structs have a new public field: `DownloadJob` and `SubmitParams` have
  `torrent_stall_timeout_secs`, and `TorrentConfig` has `stall_timeout_secs`. Code that builds one of them with a
  struct literal that names every field no longer compiles: add the field, or end the literal with
  `..Default::default()`. Code that starts from `DownloadJob::new(url)`, `SubmitParams::new(url)` or
  `TorrentConfig::default()` and changes fields needs no change. Saved configurations and JSON clients of the
  daemon are not affected: the three fields are optional.

### pt-BR
- **Biblioteca (quebra):** três structs têm um campo público novo: `DownloadJob` e `SubmitParams` têm
  `torrent_stall_timeout_secs`, e `TorrentConfig` tem `stall_timeout_secs`. Código que monta uma delas escrevendo
  todos os campos deixa de compilar: acrescente o campo, ou termine com `..Default::default()`. Código que parte
  de `DownloadJob::new(url)`, de `SubmitParams::new(url)` ou de `TorrentConfig::default()` e altera campos não
  precisa mudar. Configurações salvas e clientes JSON do serviço não são afetados: os três campos são opcionais.

### es
- **Biblioteca (cambio incompatible):** tres structs tienen un campo público nuevo: `DownloadJob` y `SubmitParams`
  tienen `torrent_stall_timeout_secs`, y `TorrentConfig` tiene `stall_timeout_secs`. El código que construye una
  de ellas escribiendo todos los campos deja de compilar: añade el campo, o termina con `..Default::default()`.
  El que parte de `DownloadJob::new(url)`, de `SubmitParams::new(url)` o de `TorrentConfig::default()` y cambia
  campos no necesita cambios. Las configuraciones guardadas y los clientes JSON del servicio no se ven afectados:
  los tres campos son opcionales.
