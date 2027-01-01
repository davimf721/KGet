## Fixed

### en
- **Open a live stream that was stopped (macOS app and `kget-gui`):** a paused or cancelled recording whose file is
  there has "Open" and "Show in Finder" ("Show in Folder" in `kget-gui`). Other stopped downloads do not: their file is
  not complete. In the macOS app, "Remove and Delete File" while it records, without the queue, now also says that the
  recording stayed, and the notice of a queue that is not available no longer hides that message. For library users of
  `kget::app`: `WorkerToGuiMessage::Saved` also carries `kept_existing`.
- **Resume in the macOS app, without the queue:** Resume right as the paused download ended could show it as cancelled
  and not start it again. Versions 1.9.3 and 1.10.0 have this defect.

### pt-BR
- **Abrir uma transmissão ao vivo parada (app do macOS e `kget-gui`):** uma gravação pausada ou cancelada, com o
  arquivo no lugar, tem "Open" e "Show in Finder" ("Show in Folder" no `kget-gui`). Os outros downloads parados não:
  o arquivo deles está incompleto. No app do macOS, "Remove and Delete File" durante a gravação, sem a fila, agora
  também avisa que a gravação ficou, e o aviso de fila indisponível não esconde mais essa mensagem. Para quem usa a
  biblioteca (`kget::app`): `WorkerToGuiMessage::Saved` também leva `kept_existing`.
- **Retomar no app do macOS, sem a fila:** Retomar no instante em que o download pausado terminava podia mostrá-lo como
  cancelado, sem começar de novo. As versões 1.9.3 e 1.10.0 têm esse defeito.

### es
- **Abrir una transmisión en vivo detenida (app de macOS y `kget-gui`):** una grabación en pausa o cancelada, con su
  archivo en su lugar, tiene "Open" y "Show in Finder" ("Show in Folder" en `kget-gui`). Las demás descargas detenidas
  no: su archivo está incompleto. En la app de macOS, "Remove and Delete File" durante la grabación, sin la cola, ahora
  también avisa que la grabación quedó, y el aviso de cola no disponible ya no oculta ese mensaje. Para quien usa la
  biblioteca (`kget::app`): `WorkerToGuiMessage::Saved` también lleva `kept_existing`.
- **Reanudar en la app de macOS, sin la cola:** Reanudar en el instante en que terminaba la descarga en pausa podía
  mostrarla como cancelada, sin empezar de nuevo. Las versiones 1.9.3 y 1.10.0 tienen este defecto.
