## Fixed

### en
- **Pause and Resume of a live stream (yt-dlp):** each recording of a live stream now has a file of its own, with the
  second of its start in the name (`Title 2026-12-31 17_21_05.mp4`). Before, Resume in the same minute found the
  first recording and ended the job as completed, without recording anything more. What stays in the folder when a
  live stream is paused or cancelled: if yt-dlp and ffmpeg close the file within five seconds, a playable `.mp4`
  with its final name; otherwise a `.part`. Resume records from that moment into another file: what was broadcast
  in between is not recorded, and the earlier files are not touched. The history lists a paused recording with its
  file.

### pt-BR
- **Pausar e Retomar uma transmissão ao vivo (yt-dlp):** cada gravação de uma transmissão ao vivo agora tem um
  arquivo próprio, com o segundo do início no nome (`Título 2026-12-31 17_21_05.mp4`). Antes, Retomar no mesmo
  minuto encontrava a primeira gravação e dava o job como concluído, sem gravar mais nada. O que fica na pasta ao
  pausar ou cancelar uma transmissão: se o yt-dlp e o ffmpeg fecham o arquivo em até cinco segundos, um `.mp4` que
  toca, com o nome final; se não, um `.part`. Retomar grava a partir daquele momento em outro arquivo: o que foi
  transmitido no intervalo não é gravado, e os arquivos anteriores não são tocados. O histórico lista a gravação
  pausada com o arquivo dela.

### es
- **Pausar y Reanudar una transmisión en vivo (yt-dlp):** cada grabación de una transmisión en vivo ahora tiene un
  archivo propio, con el segundo del inicio en el nombre (`Título 2026-12-31 17_21_05.mp4`). Antes, Reanudar en el
  mismo minuto encontraba la primera grabación y daba el trabajo por completado, sin grabar nada más. Lo que queda
  en la carpeta al pausar o cancelar una transmisión: si yt-dlp y ffmpeg cierran el archivo en cinco segundos, un
  `.mp4` reproducible, con su nombre final; si no, un `.part`. Reanudar graba desde ese momento en otro archivo: lo
  transmitido en el intervalo no se graba, y los archivos anteriores no se tocan. El historial muestra la grabación
  pausada con su archivo.
