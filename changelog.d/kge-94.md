## Developer

### en
- Tests no longer open anything with the system: a magnet-link test used to start the system's torrent handler (KGet.app
  on a Mac) on every `cargo test`. Every call that opens a link, file or folder with the system now goes through one
  check. `KGET_OPEN_COMMAND` replaces the system opener (`none`, `record:<file>` to write what would be opened, `fail`,
  or `system`), and when `KGET_TEST` is set, which `.cargo/config.toml` does for everything cargo runs, kget refuses to
  open anything unless `KGET_OPEN_COMMAND` allows it.

### pt-BR
- Os testes não abrem mais nada pelo sistema: um teste de link magnet abria o programa de torrent do sistema (o KGet.app
  num Mac) a cada `cargo test`. Toda chamada que abre um link, arquivo ou pasta pelo sistema passa agora por uma única
  checagem. `KGET_OPEN_COMMAND` substitui o abridor do sistema (`none`, `record:<arquivo>` para gravar o que seria
  aberto, `fail` ou `system`), e quando `KGET_TEST` está definida, o que o `.cargo/config.toml` faz para tudo que o
  cargo roda, o kget se recusa a abrir qualquer coisa a menos que `KGET_OPEN_COMMAND` permita.

### es
- Las pruebas ya no abren nada con el sistema: una prueba de enlaces magnet abría el programa de torrent del sistema
  (KGet.app en un Mac) en cada `cargo test`. Toda llamada que abre un enlace, archivo o carpeta con el sistema pasa
  ahora por una sola comprobación. `KGET_OPEN_COMMAND` sustituye al abridor del sistema (`none`, `record:<archivo>` para
  escribir lo que se abriría, `fail` o `system`), y cuando `KGET_TEST` está definida, lo que hace `.cargo/config.toml`
  para todo lo que ejecuta cargo, kget se niega a abrir nada salvo que `KGET_OPEN_COMMAND` lo permita.
