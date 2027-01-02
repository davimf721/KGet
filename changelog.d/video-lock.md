## Fixed

### en
- **Two KGet downloading the same video to the same folder:** both yt-dlp wrote to the same partial file, and
  the first KGet ended as completed with a broken video. The second one is now refused at once, with the code
  `destination_in_use`, before yt-dlp is started and without touching the file of the first. Recordings of a
  live stream are not refused: each has a file of its own.

### pt-BR
- **Dois KGet baixando o mesmo vídeo para a mesma pasta:** os dois yt-dlp escreviam no mesmo arquivo parcial, e
  o primeiro KGet terminava como concluído com um vídeo quebrado. O segundo agora é recusado na hora, com o
  código `destination_in_use`, antes de o yt-dlp começar e sem tocar no arquivo do primeiro. Gravações de uma
  transmissão ao vivo não são recusadas: cada uma tem o seu arquivo.

### es
- **Dos KGet descargando el mismo vídeo en la misma carpeta:** los dos yt-dlp escribían en el mismo archivo
  parcial, y el primer KGet terminaba como completado con un vídeo roto. Ahora el segundo se rechaza al
  instante, con el código `destination_in_use`, antes de iniciar yt-dlp y sin tocar el archivo del primero.
  Las grabaciones de una transmisión en directo no se rechazan: cada una tiene su archivo.
