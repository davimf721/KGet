## Changed

### en
- **Resume verification:** continuing a `.part` with `-c` downloads its last 4 KB again and
  compares them with the file on disk; if the server's content changed, the download starts
  over. A `206` answer with a missing or unexpected `Content-Range` is never appended. Contributed by
  [yehia2amer](https://github.com/yehia2amer) ([#15](https://github.com/davimf721/KGet/pull/15)).

### pt-BR
- **Verificação ao retomar:** continuar um `.part` com `-c` baixa de novo os últimos 4 KB e
  compara com o arquivo em disco; se o conteúdo no servidor mudou, o download recomeça. Uma
  resposta `206` sem `Content-Range`, ou com um inesperado, nunca é anexada. Contribuição de
  [yehia2amer](https://github.com/yehia2amer) ([#15](https://github.com/davimf721/KGet/pull/15)).

### es
- **Verificación al reanudar:** continuar un `.part` con `-c` vuelve a descargar sus últimos
  4 KB y los compara con el archivo en disco; si el contenido del servidor cambió, la
  descarga empieza de nuevo. Una respuesta `206` sin `Content-Range`, o con uno inesperado,
  nunca se añade. Contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#15](https://github.com/davimf721/KGet/pull/15)).
