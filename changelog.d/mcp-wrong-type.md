## Fixed

### en
- **MCP tools no longer take an argument of the wrong type for "not given":** a `checksum` sent as a number was a
  download without any check, a `start_at` as a number started at once, a `select` as a number downloaded the
  whole torrent, and `torrent_stall_timeout_secs` or `seed_time_secs` as text (`"0"`) used the default time. Every
  tool now compares each argument with the type of its schema and answers with an error that names the argument;
  nothing is queued. `null` is still "not given", and a list may still be given as a single text.

### pt-BR
- **As ferramentas do MCP não tratam mais um argumento de tipo errado como "não informado":** um `checksum` enviado
  como número era um download sem conferência, um `start_at` como número começava na hora, um `select` como número
  baixava o torrent inteiro, e `torrent_stall_timeout_secs` ou `seed_time_secs` como texto (`"0"`) usava o tempo
  padrão. Toda ferramenta agora compara cada argumento com o tipo do seu esquema e responde com um erro que cita o
  argumento; nada entra na fila. `null` continua sendo "não informado", e uma lista ainda pode vir como um texto
  só.

### es
- **Las herramientas de MCP ya no toman un argumento de tipo incorrecto como "no indicado":** un `checksum` enviado
  como número era una descarga sin verificación, un `start_at` como número empezaba al instante, un `select` como
  número descargaba el torrent entero, y `torrent_stall_timeout_secs` o `seed_time_secs` como texto (`"0"`) usaba
  el tiempo por defecto. Cada herramienta ahora compara cada argumento con el tipo de su esquema y responde con un
  error que nombra el argumento; nada entra en la cola. `null` sigue siendo "no indicado", y una lista todavía
  puede darse como un solo texto.
