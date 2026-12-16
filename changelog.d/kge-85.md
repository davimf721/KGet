## Added

### en
- **Torrent files in the desktop app:** "Choose files..." under the URL field of a magnet link or `.torrent` lists the
  files, numbered as `kget --list-files` shows them, and downloads only the ticked ones (like `--select`). A magnet
  link first asks the swarm for the list, which can take a while; Cancel stops it.
- **Swarm statistics in the desktop app:** the "Swarm" button on a torrent card shows the peers (connected, connecting,
  known), seeders and leechers, download and upload speed, bytes downloaded and uploaded, ratio and seeding limits,
  seeding time, files selected and the trackers, as far as the torrent client reports them.
- **Rules and tags in the desktop app:** a "Rules & Tags" tab turns organizing and the built-in rules on and off, lists
  the smart rules in order, and adds, edits, moves, disables and deletes them, with the same keys and checks as
  `kget --rules add`. It also tests where a URL would go, like `kget --rules test`. Changes are saved in `config.json`,
  and a running daemon uses them for its next downloads. A "Tags" field adds tags to a download, like `--tag`.

### pt-BR
- **Arquivos de torrent no app de desktop:** "Choose files..." sob o campo de URL de um link magnet ou `.torrent`
  lista os arquivos, numerados como o `kget --list-files` mostra, e baixa só os marcados (como `--select`). Um link
  magnet primeiro pede a lista ao enxame, o que pode demorar; Cancel interrompe.
- **Estatísticas do enxame no app de desktop:** o botão "Swarm" no card de um torrent mostra os peers (conectados,
  conectando, conhecidos), seeders e leechers, velocidade de download e upload, bytes baixados e enviados, razão e
  limites de seed, tempo de seed, arquivos selecionados e os trackers, até onde o cliente de torrent os informa.
- **Regras e tags no app de desktop:** uma aba "Rules & Tags" liga e desliga a organização e as regras embutidas, lista
  as regras inteligentes em ordem e as adiciona, edita, move, desativa e apaga, com as mesmas chaves e verificações do
  `kget --rules add`. Ela também testa para onde uma URL iria, como o `kget --rules test`. As mudanças são salvas no
  `config.json`, e um daemon em execução as usa nos próximos downloads. Um campo "Tags" adiciona tags a um download,
  como `--tag`.

### es
- **Archivos de torrent en la app de escritorio:** "Choose files..." bajo el campo de URL de un enlace magnet o
  `.torrent` lista los archivos, numerados como los muestra `kget --list-files`, y descarga solo los marcados (como
  `--select`). Un enlace magnet primero pide la lista al enjambre, lo que puede tardar; Cancel lo detiene.
- **Estadísticas del enjambre en la app de escritorio:** el botón "Swarm" en la tarjeta de un torrent muestra los
  peers (conectados, conectando, conocidos), seeders y leechers, velocidad de descarga y subida, bytes descargados y
  subidos, ratio y límites de seed, tiempo de seed, archivos seleccionados y los trackers, hasta donde el cliente de
  torrent los informa.
- **Reglas y etiquetas en la app de escritorio:** una pestaña "Rules & Tags" activa y desactiva la organización y las
  reglas incluidas, lista las reglas inteligentes en orden y las añade, edita, mueve, desactiva y borra, con las mismas
  claves y comprobaciones que `kget --rules add`. También prueba adónde iría una URL, como `kget --rules test`. Los
  cambios se guardan en `config.json`, y un daemon en ejecución los usa en las próximas descargas. Un campo "Tags" añade
  etiquetas a una descarga, como `--tag`.

## Fixed

### en
- The desktop app no longer crashes when a download's error, its link or a copied link is long and has non-ASCII
  characters (for example an accented file name) where the text is shortened.

### pt-BR
- O app de desktop não fecha mais quando o erro de um download, o seu link ou um link copiado é longo e tem
  caracteres fora do ASCII (por exemplo um nome de arquivo acentuado) no ponto em que o texto é encurtado.

### es
- La app de escritorio ya no se cierra cuando el error de una descarga, su enlace o un enlace copiado es largo y tiene
  caracteres fuera del ASCII (por ejemplo un nombre de archivo con tildes) donde el texto se acorta.

## Developer

### en
- `kget::app`: `DownloadCommand::Start` has an `options` field, `StartOptions` (tags and torrent options). It is
  `#[non_exhaustive]`: build it from `StartOptions::default()`, so settings added later go there without breaking
  code that builds `Start`. `StartOptions::of(&job)` reads them back from a job. `DownloadCommand::ConfigChanged`
  hands a changed `config.json` to the worker, through the new `JobSource::set_config`.

### pt-BR
- `kget::app`: `DownloadCommand::Start` tem o campo `options`, `StartOptions` (tags e opções de torrent). Ele é
  `#[non_exhaustive]`: monte-o a partir de `StartOptions::default()`, assim configurações adicionadas depois entram
  nele sem quebrar o código que monta `Start`. `StartOptions::of(&job)` as lê de volta de um job.
  `DownloadCommand::ConfigChanged` entrega um `config.json` alterado ao worker, pelo novo `JobSource::set_config`.

### es
- `kget::app`: `DownloadCommand::Start` tiene el campo `options`, `StartOptions` (etiquetas y opciones de torrent). Es
  `#[non_exhaustive]`: constrúyalo a partir de `StartOptions::default()`, así los ajustes que se añadan después van ahí
  sin romper el código que construye `Start`. `StartOptions::of(&job)` los lee de vuelta de un trabajo.
  `DownloadCommand::ConfigChanged` entrega un `config.json` modificado al worker, mediante el nuevo
  `JobSource::set_config`.
