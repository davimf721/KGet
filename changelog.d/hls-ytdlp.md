## Added

### en
- **HLS streams:** `.m3u8` links are recognized and downloaded with yt-dlp, without `--ytdlp`. If a segment is missing,
  the download fails instead of saving a video with a gap, and two streams with the same playlist name are two files.
- **`--http`:** downloads the link itself as a file, without yt-dlp. For an `.m3u8` that is a list of TV or radio
  channels.

### pt-BR
- **Streams HLS:** links `.m3u8` são reconhecidos e baixados com o yt-dlp, sem `--ytdlp`. Se faltar um segmento, o
  download falha em vez de salvar um vídeo com uma lacuna, e dois streams com o mesmo nome de playlist são dois
  arquivos.
- **`--http`:** baixa o próprio link como arquivo, sem o yt-dlp. Para um `.m3u8` que é uma lista de canais de TV ou
  rádio.

### es
- **Streams HLS:** los enlaces `.m3u8` se reconocen y se descargan con yt-dlp, sin `--ytdlp`. Si falta un segmento, la
  descarga falla en vez de guardar un video con un hueco, y dos streams con el mismo nombre de lista son dos archivos.
- **`--http`:** descarga el propio enlace como archivo, sin yt-dlp. Para un `.m3u8` que es una lista de canales de TV o
  radio.

## Fixed

### en
- **Proxy and headers in videos:** yt-dlp uses the proxy of KGet and the headers of `-H`, which were ignored without a
  warning. Through a proxy that is not `http://`, live streams are refused: ffmpeg would connect directly.

### pt-BR
- **Proxy e cabeçalhos em vídeos:** o yt-dlp usa o proxy do KGet e os cabeçalhos de `-H`, que eram ignorados sem aviso.
  Com um proxy que não é `http://`, streams ao vivo são recusados: o ffmpeg se conectaria diretamente.

### es
- **Proxy y cabeceras en videos:** yt-dlp usa el proxy de KGet y las cabeceras de `-H`, que se ignoraban sin aviso. Con
  un proxy que no es `http://`, los streams en vivo se rechazan: ffmpeg se conectaría directamente.
