## Fixed

### en
- **Two KGet on the same file no longer damage it:** the same link started twice, or a `kget` left running after
  its app closed, both wrote to the same partial download. With `-c` the first one ended as completed with a file
  that was too long. The second one is now refused at once, before it touches anything, with an error that says
  who is downloading there (code `destination_in_use` in `--jsonl`). HTTP, WebDAV, FTP, SFTP, Metalink and model
  downloads; torrents and video are not covered yet.
- While a download runs there is a hidden, nearly empty `.<name>.kget-lock` next to the file. It is deleted at
  the end; if KGet is killed it may stay, and it can be deleted: it locks nothing by being there.

### pt-BR
- **Dois KGet no mesmo arquivo não o estragam mais:** o mesmo link iniciado duas vezes, ou um `kget` que ficou
  rodando depois de o app fechar, gravavam no mesmo download parcial. Com `-c`, o primeiro terminava como
  concluído com um arquivo grande demais. O segundo agora é recusado na hora, antes de tocar em qualquer coisa,
  com um erro que diz quem está baixando ali (código `destination_in_use` no `--jsonl`). HTTP, WebDAV, FTP, SFTP,
  Metalink e modelos; torrents e vídeo ainda não estão cobertos.
- Enquanto um download roda, há um `.<nome>.kget-lock` oculto e quase vazio ao lado do arquivo. Ele é apagado no
  fim; se o KGet for encerrado à força pode ficar, e pode ser apagado: sozinho ele não trava nada.

### es
- **Dos KGet sobre el mismo archivo ya no lo dañan:** el mismo enlace iniciado dos veces, o un `kget` que siguió
  en marcha después de cerrarse su app, escribían en la misma descarga parcial. Con `-c`, el primero terminaba
  como completado con un archivo demasiado largo. El segundo ahora se rechaza al instante, antes de tocar nada,
  con un error que dice quién está descargando ahí (código `destination_in_use` en `--jsonl`). HTTP, WebDAV, FTP,
  SFTP, Metalink y modelos; los torrents y el vídeo aún no están cubiertos.
- Mientras una descarga está en marcha hay un `.<nombre>.kget-lock` oculto y casi vacío junto al archivo. Se
  borra al terminar; si se mata KGet puede quedar, y se puede borrar: por sí solo no bloquea nada.
