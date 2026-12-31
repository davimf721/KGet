## Fixed

### en
- **Cancelling a video stops its ffmpeg too:** when yt-dlp downloaded through ffmpeg (a live stream, for one),
  cancelling or pausing stopped only yt-dlp. ffmpeg went on downloading, the job was shown as cancelled, and
  `kget`, Resume and quitting the app waited until ffmpeg ended by itself. Now yt-dlp and everything it started are
  stopped together, also when the daemon stops or the app is closed. On macOS and Linux they are first asked to stop,
  so that ffmpeg closes its file, and stopped at once after five seconds.

### pt-BR
- **Cancelar um vídeo encerra também o ffmpeg dele:** quando o yt-dlp baixava pelo ffmpeg (uma transmissão ao vivo,
  por exemplo), cancelar ou pausar encerrava só o yt-dlp. O ffmpeg seguia baixando, o item aparecia como cancelado, e o
  `kget`, o Retomar e a saída do app esperavam o ffmpeg terminar sozinho. Agora o yt-dlp e tudo o que ele iniciou são
  encerrados juntos, também quando o serviço para ou o app é fechado. No macOS e no Linux eles recebem primeiro o
  pedido para parar, para o ffmpeg fechar o arquivo, e são encerrados de vez depois de cinco segundos.

### es
- **Cancelar un video detiene también su ffmpeg:** cuando yt-dlp descargaba con ffmpeg (una transmisión en vivo, por
  ejemplo), cancelar o pausar detenía solo yt-dlp. ffmpeg seguía descargando, el elemento aparecía como cancelado, y
  `kget`, Reanudar y la salida de la app esperaban a que ffmpeg terminara solo. Ahora yt-dlp y todo lo que inició se
  detienen juntos, también cuando el servicio se detiene o la app se cierra. En macOS y Linux primero se les pide
  parar, para que ffmpeg cierre su archivo, y se detienen de inmediato después de cinco segundos.
