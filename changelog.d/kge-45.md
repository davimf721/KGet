## Fixed

### en
- **Videos from the macOS app:** opened from the Finder, the app found yt-dlp but not ffmpeg, so a video came as
  two files (picture and sound) and KGet reported a file that did not exist. KGet now finds ffmpeg next to yt-dlp
  and in the same places as yt-dlp, and passes it on. Without ffmpeg it downloads a format that comes as one file,
  says so, and `kget --doctor` shows where ffmpeg is. A download that reports a missing file now fails with the
  reason.

### pt-BR
- **Vídeos pelo app do macOS:** aberto pelo Finder, o app achava o yt-dlp mas não o ffmpeg, então o vídeo vinha em
  dois arquivos (imagem e som) e o KGet informava um arquivo que não existia. Agora o KGet procura o ffmpeg na pasta
  do yt-dlp e nos mesmos lugares do yt-dlp, e o repassa. Sem ffmpeg, baixa um formato que vem num arquivo só e
  avisa, e o `kget --doctor` mostra onde está o ffmpeg. Um download que informa um arquivo inexistente agora falha
  com o motivo.

### es
- **Videos desde la app de macOS:** abierta desde el Finder, la app encontraba yt-dlp pero no ffmpeg, así que el
  video llegaba en dos archivos (imagen y sonido) y KGet informaba un archivo que no existía. Ahora KGet busca ffmpeg
  en la carpeta de yt-dlp y en los mismos lugares que yt-dlp, y se lo pasa. Sin ffmpeg, descarga un formato que viene
  en un solo archivo y lo avisa, y `kget --doctor` muestra dónde está ffmpeg. Una descarga que informa un archivo
  inexistente ahora falla con el motivo.
