## Added

### en
- **Bandwidth profiles by time of day:** `bandwidth.profiles` in `config.json` sets a global limit for the whole queue
  per local time range, for example 2 MiB/s from 08:00 to 18:00 and no limit otherwise. A range can cross midnight
  (`23:00` to `06:00`). When ranges overlap, the lowest limit wins. The daemon switches ranges on time, and running
  downloads change speed without restarting. Applies to HTTP(S) (also `-a`, `hf://` and `ollama://`), FTP and SFTP;
  torrents and yt-dlp are not limited.
- **Metered network mode:** `kget queue throttle on` limits the whole queue (256 KiB/s by default, or
  `--limit 500K`), `kget queue throttle on --pause` pauses it, and `kget queue throttle off` resumes the jobs that it
  paused. The mode overrides the profiles and survives a daemon restart. FTP and SFTP cannot stop mid-file, so in pause
  mode they finish the current file at the metered limit.
- `kget queue list` and `kget --doctor` show the profile in force and the metered mode. `--doctor` also reports invalid
  profile times.
- **Daemon protocol:** new methods `throttle.get` and `throttle.set`. A job paused by metered mode has
  `metered_pause: true` in its snapshot. Existing methods and fields are unchanged.

### pt-BR
- **Perfis de banda por horário:** `bandwidth.profiles` no `config.json` define um limite global para a fila inteira
  por faixa de horário local, por exemplo 2 MiB/s das 08:00 às 18:00 e sem limite no resto do dia. Uma faixa pode
  passar da meia-noite (`23:00` a `06:00`). Quando faixas se sobrepõem, vale o menor limite. O daemon troca de faixa
  na hora, e os downloads em andamento mudam de velocidade sem reiniciar. Vale para HTTP(S) (também `-a`, `hf://` e
  `ollama://`), FTP e SFTP; torrents e yt-dlp não são limitados.
- **Modo rede limitada:** `kget queue throttle on` limita a fila inteira (256 KiB/s por padrão, ou `--limit 500K`),
  `kget queue throttle on --pause` pausa a fila, e `kget queue throttle off` retoma os jobs que ele pausou. O modo
  tem prioridade sobre os perfis e sobrevive a um reinício do daemon. FTP e SFTP não param no meio de um arquivo,
  então no modo pausa terminam o arquivo atual no limite da rede limitada.
- `kget queue list` e `kget --doctor` mostram o perfil em vigor e o modo rede limitada. O `--doctor` também aponta
  horários inválidos nos perfis.
- **Protocolo do daemon:** novos métodos `throttle.get` e `throttle.set`. Um job pausado pelo modo rede limitada tem
  `metered_pause: true` no snapshot. Os métodos e campos existentes não mudam.

### es
- **Perfiles de ancho de banda por horario:** `bandwidth.profiles` en `config.json` define un límite global para toda
  la cola por franja de hora local, por ejemplo 2 MiB/s de 08:00 a 18:00 y sin límite el resto del día. Una franja
  puede pasar la medianoche (`23:00` a `06:00`). Cuando las franjas se superponen, gana el límite más bajo. El daemon
  cambia de franja a la hora, y las descargas en curso cambian de velocidad sin reiniciarse. Se aplica a HTTP(S)
  (también `-a`, `hf://` y `ollama://`), FTP y SFTP; los torrents y yt-dlp no se limitan.
- **Modo red medida:** `kget queue throttle on` limita toda la cola (256 KiB/s por defecto, o `--limit 500K`),
  `kget queue throttle on --pause` pausa la cola, y `kget queue throttle off` reanuda los trabajos que pausó. El modo
  tiene prioridad sobre los perfiles y sobrevive a un reinicio del daemon. FTP y SFTP no se detienen en mitad de un
  archivo, así que en el modo pausa terminan el archivo actual al límite de la red medida.
- `kget queue list` y `kget --doctor` muestran el perfil vigente y el modo red medida. `--doctor` también señala horas
  inválidas en los perfiles.
- **Protocolo del daemon:** nuevos métodos `throttle.get` y `throttle.set`. Un trabajo pausado por el modo red medida
  tiene `metered_pause: true` en su snapshot. Los métodos y campos existentes no cambian.

## Changed

### en
- The daemon's queue database (`jobs.db`) moves to schema version 3, with a `scheduled_at` column and a `settings`
  table. The upgrade happens automatically on the first start and keeps the queued jobs.

### pt-BR
- O banco da fila do daemon (`jobs.db`) passa para a versão 3 do esquema, com a coluna `scheduled_at` e a tabela
  `settings`. A atualização acontece sozinha no primeiro início e mantém os jobs da fila.

### es
- La base de datos de la cola del daemon (`jobs.db`) pasa a la versión 3 del esquema, con la columna `scheduled_at` y
  la tabla `settings`. La actualización ocurre sola en el primer arranque y conserva los trabajos de la cola.
