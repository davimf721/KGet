## Added

### en
- **Remux:** `kget --remux <format> <file>` copies a local media file into another container
  with ffmpeg, without re-encoding, keeping every video, audio and subtitle track. Data
  tracks, such as the timecode of a camera or phone `.mov`, are left out: no container
  written here takes them. It never writes over its own input, a failed run leaves existing
  files as they were, and an `-O` name of another format than the one asked for is refused.
  Contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#17](https://github.com/davimf721/KGet/pull/17)).

### pt-BR
- **Remux:** `kget --remux <formato> <arquivo>` copia um arquivo de mídia local para outro
  contêiner com ffmpeg, sem recodificar, mantendo todas as faixas de vídeo, áudio e legenda.
  Faixas de dados, como o timecode de um `.mov` de câmera ou celular, ficam de fora: nenhum
  contêiner gravado aqui as aceita. Nunca grava sobre a própria entrada, uma execução com
  falha deixa os arquivos existentes como estavam, e um nome em `-O` de formato diferente do
  pedido é recusado. Contribuição de [yehia2amer](https://github.com/yehia2amer)
  ([#17](https://github.com/davimf721/KGet/pull/17)).

### es
- **Remux:** `kget --remux <formato> <archivo>` copia un archivo multimedia local a otro
  contenedor con ffmpeg, sin recodificar y conservando todas las pistas de vídeo, audio y
  subtítulos. Las pistas de datos, como el timecode de un `.mov` de cámara o teléfono, quedan
  fuera: ningún contenedor escrito aquí las acepta. Nunca escribe sobre su propia entrada,
  una ejecución fallida deja los archivos existentes como estaban, y un nombre en `-O` de
  otro formato que el pedido se rechaza. Contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#17](https://github.com/davimf721/KGet/pull/17)).
