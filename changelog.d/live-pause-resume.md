## Fixed

### en
- **Pause and Resume of a live stream (yt-dlp):** each recording of a live stream now has a file of its own, with the
  second of its start in the name (`Title 2026-12-31 17_21_05.mp4`). Before, Resume in the same minute found the
  first recording and ended the job as completed, without recording anything more. What stays in the folder when a
  live stream is paused or cancelled: if yt-dlp and ffmpeg close the file within five seconds, a playable `.mp4`
  with its final name; otherwise a `.part`. Resume records from that moment into another file: what was broadcast
  in between is not recorded, and the earlier files are not touched. The history lists a paused recording with its
  file.
- **The list while a live stream is paused (macOS app and `kget-gui`):** a paused or cancelled recording shows the
  name and size of its file, and Resume clears them, because the next recording is another file. In the macOS app,
  "Remove and Delete File" while it records again deletes no file: the earlier recordings and the one in progress stay
  in the folder. It does not delete a stopped recording either, and says so. For library users of `kget::app`: the new
  `WorkerToGuiMessage::Saved` carries the path and size.
- **The end of a download in the macOS app, without the queue:** the last line from the engine could be lost when it
  ended, so the row missed the name of the saved file or the error message.

### pt-BR
- **Pausar e Retomar uma transmissão ao vivo (yt-dlp):** cada gravação de uma transmissão ao vivo agora tem um
  arquivo próprio, com o segundo do início no nome (`Título 2026-12-31 17_21_05.mp4`). Antes, Retomar no mesmo
  minuto encontrava a primeira gravação e dava o job como concluído, sem gravar mais nada. O que fica na pasta ao
  pausar ou cancelar uma transmissão: se o yt-dlp e o ffmpeg fecham o arquivo em até cinco segundos, um `.mp4` que
  toca, com o nome final; se não, um `.part`. Retomar grava a partir daquele momento em outro arquivo: o que foi
  transmitido no intervalo não é gravado, e os arquivos anteriores não são tocados. O histórico lista a gravação
  pausada com o arquivo dela.
- **A lista com uma transmissão ao vivo pausada (app do macOS e `kget-gui`):** uma gravação pausada ou cancelada
  mostra o nome e o tamanho do arquivo dela, e Retomar os limpa, porque a próxima gravação é outro arquivo. No app do
  macOS, "Remove and Delete File" enquanto grava de novo não apaga nenhum arquivo: as gravações anteriores e a que
  está em curso ficam na pasta. Uma gravação parada também não é apagada, e o app avisa. Para quem usa a biblioteca
  (`kget::app`): a nova mensagem `WorkerToGuiMessage::Saved` leva o caminho e o tamanho.
- **O fim de um download no app do macOS, sem a fila:** a última linha do motor podia se perder quando ele terminava,
  e a linha do download ficava sem o nome do arquivo salvo ou sem a mensagem de erro.

### es
- **Pausar y Reanudar una transmisión en vivo (yt-dlp):** cada grabación de una transmisión en vivo ahora tiene un
  archivo propio, con el segundo del inicio en el nombre (`Título 2026-12-31 17_21_05.mp4`). Antes, Reanudar en el
  mismo minuto encontraba la primera grabación y daba el trabajo por completado, sin grabar nada más. Lo que queda
  en la carpeta al pausar o cancelar una transmisión: si yt-dlp y ffmpeg cierran el archivo en cinco segundos, un
  `.mp4` reproducible, con su nombre final; si no, un `.part`. Reanudar graba desde ese momento en otro archivo: lo
  transmitido en el intervalo no se graba, y los archivos anteriores no se tocan. El historial muestra la grabación
  pausada con su archivo.
- **La lista con una transmisión en vivo en pausa (app de macOS y `kget-gui`):** una grabación en pausa o cancelada
  muestra el nombre y el tamaño de su archivo, y Reanudar los borra de la lista, porque la próxima grabación es otro
  archivo. En la app de macOS, "Remove and Delete File" mientras graba de nuevo no elimina ningún archivo: las
  grabaciones anteriores y la que está en curso quedan en la carpeta. Una grabación detenida tampoco se elimina, y la
  app lo avisa. Para quien usa la biblioteca (`kget::app`): el nuevo mensaje `WorkerToGuiMessage::Saved` lleva la ruta
  y el tamaño.
- **El final de una descarga en la app de macOS, sin la cola:** la última línea del motor podía perderse cuando este
  terminaba, y la fila quedaba sin el nombre del archivo guardado o sin el mensaje de error.
