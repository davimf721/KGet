## Fixed

### en
- **MCP `download` no longer takes a time of the wrong type for "not given":** `torrent_stall_timeout_secs` or
  `seed_time_secs` sent as text (`"0"`), as a negative number or as a fraction was ignored, and the download
  started with the default time. The tool now answers with an error that names the argument, and nothing is
  queued.

### pt-BR
- **O `download` do MCP não trata mais um tempo de tipo errado como "não informado":** `torrent_stall_timeout_secs`
  ou `seed_time_secs` enviado como texto (`"0"`), como número negativo ou como fração era ignorado, e o download
  começava com o tempo padrão. A ferramenta agora responde com um erro que cita o argumento, e nada entra na
  fila.

### es
- **El `download` de MCP ya no toma un tiempo de tipo incorrecto como "no indicado":** `torrent_stall_timeout_secs`
  o `seed_time_secs` enviado como texto (`"0"`), como número negativo o como fracción se ignoraba, y la descarga
  empezaba con el tiempo por defecto. La herramienta ahora responde con un error que nombra el argumento, y nada
  entra en la cola.
