# Registro de cambios

[English](../CHANGELOG.md) | [Português](CHANGELOG.pt-BR.md) | [Español](CHANGELOG.es.md)

Todos los cambios notables en este proyecto serán documentados en este archivo.

El formato está basado en [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
y este proyecto se adhiere al [Versionado Semántico](https://semver.org/spec/v2.0.0.html).

## [1.11.0] - 2027-01-01

**Windows, instalado con el `.msi`: cierra KGet antes de actualizar desde la 1.10.0.** El instalador cierra lo que esté
abierto sin preguntar. A partir de la 1.11.0, KGet se niega a actualizar con otro abierto y muestra qué cerrar.
También en esta versión: una descarga reanudada ya no termina como completa con parte del archivo faltante, un torrent
que no recibe datos termina con un error en vez de esperar para siempre, cada grabación de una transmisión en vivo queda
en un archivo propio, se corrigieron más casos en los que KGet podía tocar el archivo de otro programa, y `kget --remux`
copia un archivo multimedia a otro formato sin recodificar.

### Añadido
- **Política de privacidad:** [PRIVACY.md](https://github.com/davimf721/KGet/blob/main/PRIVACY.md) (en inglés) dice qué
  guarda KGet en tu equipo, qué envía y a quién, y cómo borrarlo. El paquete de winget enlaza a él.
- **Remux:** `kget --remux <formato> <archivo>` copia un archivo multimedia local a otro
  contenedor con ffmpeg, sin recodificar y conservando todas las pistas de vídeo, audio y
  subtítulos. Las pistas de datos, como el timecode de un `.mov` de cámara o teléfono, quedan
  fuera. Nunca escribe sobre su propia entrada, una ejecución fallida o cancelada (Ctrl+C)
  deja los archivos existentes como estaban y ningún archivo parcial, y un nombre en `-O` de
  otro formato que el pedido se rechaza. Para quien usa la biblioteca: `kget::remux_lossless` hace
  lo mismo, y `remux_lossless_until` se puede cancelar. Contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#17](https://github.com/davimf721/KGet/pull/17)).
- **El tiempo que un torrent espera sin datos, en más lugares:** `kget queue add --torrent-stall-timeout <duración>`
  lo define para un job del servicio, y `--via-daemon` ahora pasa la opción (antes se rechazaba). El `submit` del
  servicio acepta `torrent_stall_timeout_secs`, y la herramienta `download` del servidor MCP también. Para elegirlo
  una vez para todo torrent, define `"stall_timeout_secs"` (segundos) en la sección `torrent` de `config.json`. El
  tiempo del propio job va primero, luego `KGET_TORRENT_STALL_TIMEOUT`, luego la configuración. `0` sigue esperando
  para siempre, y sin ninguno el tiempo es de 10 minutos para un torrent que no tiene nada y 60 para uno con datos.

### Cambiado
- **Actualizar la instalación con el `.msi` de Windows pide cerrar KGet antes:** `kget update` y el botón **Update** de
  la app ya no abren el instalador mientras otro `kget` o `kget-gui` de la misma instalación esté abierto. El instalador
  lo cerraba sin preguntar y detenía los demás programas de su terminal, como un Ctrl+C. Ahora KGet muestra qué cerrar,
  con los números de los procesos (PID), y termina con un error (`update_in_use` con `--jsonl`). El daemon cuenta:
  detenlo con `kget daemon stop` (la app detiene su propio daemon). La extensión del navegador no cuenta: vuelve a
  iniciar KGet. `winget upgrade` y un `.msi` que abres tú mismo no pasan por KGet y siguen cerrando lo que esté abierto.
- **Verificación al reanudar:** continuar un `.part` con `-c` vuelve a descargar sus últimos
  4 KB y los compara con el archivo en disco; si el contenido del servidor cambió, la
  descarga empieza de nuevo. Una respuesta `206` sin `Content-Range`, o con uno inesperado,
  nunca se añade. Contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#15](https://github.com/davimf721/KGet/pull/15)).
- **Un torrent sin datos ya no espera para siempre:** un torrent que no recibió nada durante 10 minutos, o que se
  detuvo a la mitad durante 60 minutos, ahora termina con el error `torrent_stalled`, que lo dice y permite
  reintentar. Lo descargado se conserva, y reintentar continúa desde ahí. `--torrent-stall-timeout <duración>` cambia
  el tiempo (`0` espera para siempre, como antes); `KGET_TORRENT_STALL_TIMEOUT=<duración>` lo hace para toda descarga,
  también en el servicio y las apps. En ambos, un número sin unidad son minutos.
- `kget queue list` muestra, debajo de un torrent en curso, por qué no recibe nada y desde hace cuánto, como ya lo
  hacen las apps.

### Corregido
- **Un checksum incorrecto ya no borra el archivo de otro programa:** con `--checksum`, `--checksum-url`, y `--sha256`
  en FTP y SFTP, el archivo ya tenía su nombre final mientras se comprobaba. Si otro programa ponía allí un archivo
  propio mientras tanto y el checksum era incorrecto, KGet borraba ese archivo. Ahora la descarga se comprueba mientras
  todavía es un archivo `.part` y solo recibe el nombre si el checksum es correcto. Un archivo que iba a reemplazar
  queda intacto hasta entonces.
- **Un archivo creado en el último instante ya no se pierde:** cuando otro programa creaba un archivo con el nombre de
  una descarga en el momento en que la descarga terminaba, KGet escribía encima. Ahora ese archivo se conserva y la
  descarga recibe un nombre libre, como `nombre (1)`. Se aplica a HTTP, turbo, FTP, SFTP y WebDAV. En discos que no
  renombran en un solo paso (exFAT y FAT32 en macOS) queda un caso: un programa que escriba sobre el nombre final en el
  último instante pierde su archivo.
- **Un servicio terminado a la fuerza ya no toma archivos de otros programas como suyos:** si `kget daemon` se cerraba a
  la fuerza mientras una descarga conectaba, y otro programa ponía un archivo con ese nombre en la carpeta, la descarga
  reanudada lo reemplazaba, o continuaba un `.part` que no era suyo. Ahora el servicio anota en el disco qué archivo es
  de la descarga antes de darle el nombre. Un archivo de otro programa con el nombre final se conserva y la descarga
  recibe un nombre libre. Un `.part` que no es de la descarga ya no se continúa: la descarga empieza de nuevo, sobre
  él, como lo hace una descarga nueva. Un límite: en un disco FAT o exFAT en Linux, un `.part` no se reconoce como de
  la descarga después de montar el disco otra vez (un corte de luz, por ejemplo), y esa descarga empieza desde cero.
  Mientras una descarga terminada toma el lugar de un archivo, ese archivo es por un momento un `.kget-<id>.swap` oculto
  a su lado. Si KGet se cierra a la fuerza justo entonces, el oculto puede quedar; la siguiente descarga con ese nombre
  lo borra, o le devuelve un nombre visible.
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
- **Abrir una transmisión en vivo detenida (app de macOS y `kget-gui`):** una grabación en pausa o cancelada, con su
  archivo en su lugar, tiene "Open" y "Show in Finder" ("Show in Folder" en `kget-gui`). Las demás descargas detenidas
  no: su archivo está incompleto. En la app de macOS, "Remove and Delete File" durante la grabación, sin la cola, ahora
  también avisa que la grabación quedó, y el aviso de cola no disponible ya no oculta ese mensaje. Para quien usa la
  biblioteca (`kget::app`): `WorkerToGuiMessage::Saved` también lleva `kept_existing`.
- **Reanudar en la app de macOS, sin la cola:** Reanudar en el instante en que terminaba la descarga en pausa podía
  mostrarla como cancelada, sin empezar de nuevo. Las versiones 1.9.0 a 1.10.0 tienen este defecto.
- **El enlace de una descarga completada podía quedar en el archivo de la cola hasta que el servicio iniciara otra
  vez:** la cola quita los secretos de un enlace cuando su descarga termina, pero una copia antigua de esa fila podía
  quedar en espacio no usado de `jobs.db`. Solo el siguiente inicio del servicio la quitaba. Ahora el archivo se
  reescribe cuando la cola no tiene más que hacer y cuando el servicio se detiene. El archivo siempre fue legible solo
  por su dueño.
- **Una descarga reanudada podía terminar como completa con parte del archivo faltando:** con un servidor que no
  informa el tamaño del archivo al responder una reanudación, y que envía menos de lo pedido, `kget -c` tomaba el
  final de esa respuesta por el final del archivo. Ahora pide el resto, trozo a trozo, hasta que el servidor dice
  que no hay más. Un servidor que envía en trozos un archivo de tamaño conocido tampoco agota ya los intentos. Si un
  servidor así rechaza esa última petición (un enlace de un solo uso, por ejemplo), la descarga termina con su error
  y el `.part` se conserva: un error no se toma por el final del archivo.
- **App de escritorio, Rules & Tags:** la carpeta de una regla ya no tiene un cuadrado vacío delante; la línea ahora
  dice `folder=ISOs tags=linux`.
- **Una actualización cancelada de la app ya no pide la versión nueva:** si cancelabas mientras la app de escritorio
  aún descargaba la lista de checksums, KGet pedía la versión nueva y solo entonces se detenía. Ahora se detiene antes
  de esa petición. En ninguno de los casos se instalaba nada.
- **Cancelar un video detiene también su ffmpeg:** cuando yt-dlp descargaba con ffmpeg (una transmisión en vivo, por
  ejemplo), cancelar o pausar detenía solo yt-dlp. ffmpeg seguía descargando, el elemento aparecía como cancelado, y
  `kget`, Reanudar y la salida de la app esperaban a que ffmpeg terminara solo. Ahora yt-dlp y todo lo que inició se
  detienen juntos, también cuando el servicio se detiene o la app se cierra. En macOS y Linux primero se les pide
  parar, para que ffmpeg cierre su archivo, y se detienen de inmediato después de cinco segundos.
- **yt-dlp en Windows:** KGet también busca yt-dlp y ffmpeg en las carpetas de winget, Scoop, Chocolatey, pipx y
  `pip --user`, y ya no en carpetas de macOS. Cuando falta yt-dlp, el mensaje dice cómo instalarlo en tu sistema, en
  lugar de sugerir siempre `brew`.
  Contribución de [yehia2amer](https://github.com/yehia2amer) ([#167](https://github.com/davimf721/KGet/pull/167)).

### Seguridad
- **Linux, conexión más segura con el escritorio:** otro programa del mismo usuario podía cortar la conexión de KGet
  con D-Bus, el canal que usa para las contraseñas guardadas, las notificaciones, el icono de la bandeja y los lectores
  de pantalla, o hacer que la app de escritorio usara mucha memoria (RUSTSEC-2026-0740, RUSTSEC-2026-0741). KGet ahora
  usa versiones corregidas de las bibliotecas `zbus` y `zvariant`. También traen la corrección de RUSTSEC-2026-0724
  que faltaba para el icono de la bandeja y el soporte para lectores de pantalla. El fallo no daba acceso a archivos ni
  a contraseñas, y macOS y Windows no estaban afectados.
- **Linux, `zbus` más nuevo:** la biblioteca que KGet usa para hablar con el escritorio tenía un fallo que podía hacer
  que un programa dejara de responderle (RUSTSEC-2026-0752). En KGet, eso solo podía afectar al icono de la bandeja y al
  soporte para lectores de pantalla de la app de escritorio, y no conocemos ningún caso. Ahora se usan versiones
  corregidas; macOS y Windows no estaban afectados.

### Desarrollo
- **Guía de la app de escritorio:** `docs/DESKTOP.md` y sus traducciones ahora muestran las pantallas que describen,
  tomadas de la 1.10.0.
- **Las pruebas nunca tocan tu propio KGet:** algunas pruebas de las versiones hasta la 1.10.0 abrían el historial
  real del ordenador en el que se ejecutaban, y podían quitar secretos de los enlaces guardados allí. Ahora cada
  prueba tiene una configuración temporal, y KGet se detiene con un mensaje si `KGET_TEST` está definida y
  `KGET_CONFIG_DIR` no. Esto incluye `cargo run` en este repositorio: define `KGET_CONFIG_DIR` con una carpeta de
  pruebas. `run-tests.sh` crea una.
- **Pruebas de la app de macOS:** los procesos auxiliares de las pruebas terminan solos cuando se interrumpe una
  ejecución, y cada clase de pruebas usa su propia carpeta de configuración.
- **Sin dependencias retiradas:** siete paquetes estaban en versiones que sus autores retiraron de crates.io (`serde`,
  `serde_core`, `serde_derive`, `async-executor`, `clipboard-win`, `owned_ttf_parser` y `pin-project-lite`). Ahora están
  en versiones corregidas. El fallo de `async-executor`, usado por la app de escritorio en Linux, podía en casos raros
  usar memoria ya liberada al cerrarse una conexión D-Bus.

### Notas de actualización
- **Windows, instalado con el `.msi` o winget: cierra todo antes de esta actualización.** La actualización desde la
  1.10.0 todavía la hace la 1.10.0, que no comprueba qué está abierto. Espera tus descargas o páusalas, sal de la app de
  escritorio, cierra cualquier `kget` en una terminal y ejecuta `kget daemon stop`. Si no, el instalador los cierra, y
  otros programas en la misma terminal que un `kget` también pueden detenerse, como con Ctrl+C. Si actualizas desde la
  ventana de la propia app, deja abierta solo esa ventana.
- **Los torrents que no reciben datos ahora terminan con un error:** tras 10 minutos sin nada, o 60 minutos detenidos a
  la mitad. Lo descargado se conserva, y reintentar continúa desde ahí. Para esperar para siempre, como antes, pon
  `"stall_timeout_secs": 0` en la sección `torrent` de `config.json`, o usa `--torrent-stall-timeout 0` en una sola
  descarga.
- **Revisa los archivos que reanudaste con `kget -c`:** con un servidor que no dice el tamaño del archivo al responder a
  una reanudación, y que envía menos de lo pedido, versiones anteriores podían guardar como completo un archivo
  incompleto. Es raro, y esta versión no repara esos archivos. Si uno no se abre, o su checksum es incorrecto,
  descárgalo de nuevo.
- **El daemon:** si estaba en ejecución durante la actualización, reinícialo (`kget daemon stop` y luego `kget daemon`)
  para que use la versión nueva.
- **Biblioteca (cambio incompatible):** tres structs tienen un campo público nuevo: `DownloadJob` y `SubmitParams`
  tienen `torrent_stall_timeout_secs`, y `TorrentConfig` tiene `stall_timeout_secs`. El código que construye una
  de ellas escribiendo todos los campos deja de compilar: añade el campo, o termina con `..Default::default()`.
  El que parte de `DownloadJob::new(url)`, de `SubmitParams::new(url)` o de `TorrentConfig::default()` y cambia
  campos no necesita cambios. Las configuraciones guardadas y los clientes JSON del servicio no se ven afectados:
  los tres campos son opcionales.

## [1.10.0] - 2026-12-27

**Lee esto antes de actualizar.** La primera vez que KGet 1.10.0 abre el historial, quita secretos como `?token=...` de
los enlaces que ya están guardados allí. **No se puede deshacer.** Para conservar esos enlaces, cierra KGet y pon la
línea `"privacy": {"hide_link_secrets": false}` en `config.json` antes de actualizar; dónde está ese archivo, y los
demás pasos, están en las Notas de actualización, más abajo. KGet 1.9 no tiene un comando para esto.
**La 1.10.0 también corrige una pérdida de archivos que afecta a las versiones 1.8.0 a 1.9.3:** una descarga de la cola
en segundo plano podía reemplazar otro archivo con el mismo nombre, o mezclarse con él. Las Notas de actualización dicen
qué archivos revisar.
También hay novedades: las apps de macOS, Windows y Linux se actualizan desde su propia ventana, las descargas de la app
de macOS siguen con la ventana cerrada, los enlaces con patrón y el contenido de un ZIP se ven antes de la descarga, y
los torrents ya no se quedan en 0% sin explicación.

### Añadido
- **Listar las URLs de un patrón:** `kget --expand-url "https://example.com/f[01-10].zip"`
  muestra las URLs que `--glob` descargaría, sin descargar. Con `--jsonl` es un evento
  `url_list` con la ruta de cada archivo, para apps que usan la CLI. En la biblioteca,
  `expand_url_jobs` devuelve las descargas y `UrlPatternError` dice qué está mal. Usa los
  patrones de `--glob`, contribución de [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **App de macOS, un solo conjunto de ajustes:** la carpeta de descargas, el límite de velocidad y la
  ruta de yt-dlp elegidos en Settings ahora también se guardan en `config.json`, así que la cola de
  descargas y la extensión del navegador usan los mismos. El límite de velocidad se reparte entre todas
  las descargas de la cola. Si la cola aún no puede guardar en la carpeta elegida, la ventana lo avisa y
  ofrece reiniciarla; sus descargas se pausan y continúan.
- **Patrones de URL en la cola del daemon:** `kget queue add --glob "https://example.com/f[01-10].zip"`
  y `kget --glob --via-daemon` ponen en la cola un trabajo por URL. `-O` pasa a ser la carpeta, y no se
  reemplaza ningún archivo. Usa los patrones de `--glob`, contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#14](https://github.com/davimf721/KGet/pull/14)).
- **Servidor MCP:** la nueva herramienta `preview_zip`, solo de lectura, lista los archivos de un ZIP,
  de una URL o de un archivo dentro de la carpeta permitida, sin descargarlo. `download` acepta
  `auto_referer`. La vista previa de ZIP y el `Referer` automático son contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16),
  [#13](https://github.com/davimf721/KGet/pull/13)).
- **App de escritorio (Windows y Linux): ver el contenido de un ZIP antes de descargarlo.** Para un enlace `http` o
  `https` a un `.zip`, **Show Files…** muestra el nombre y el tamaño de cada archivo y el total. Usa la vista
  previa de ZIP, contribución de [yehia2amer](https://github.com/yehia2amer)
  ([#16](https://github.com/davimf721/KGet/pull/16)).
- **App de macOS, `Referer` automático:** Settings > Downloads > Privacy tiene un interruptor para apagarlo,
  en las descargas de la app y del daemon. `kget config set optimization.auto_referer false` hace lo mismo.
  El `Referer` automático fue una contribución de [yehia2amer](https://github.com/yehia2amer)
  ([#13](https://github.com/davimf721/KGet/pull/13)).
- **App de macOS: ver el contenido de un ZIP antes de descargarlo.** Para un enlace `http` o
  `https` a un `.zip`, la ventana New Download tiene **Show Files…**, con el nombre y el tamaño de
  cada archivo y el total. Usa la vista previa de ZIP, contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).
- **Interfaz de terminal:** un patrón de URL como `f[01-10].zip` o `{a,b}.zip` muestra cuántos
  enlaces va a añadir y pide confirmación. `z` lista los archivos dentro del ZIP seleccionado sin
  descargarlo; Tab hace lo mismo con el enlace que se está escribiendo. Ambas parten del trabajo de
  [yehia2amer](https://github.com/yehia2amer) ([#14](https://github.com/davimf721/KGet/pull/14),
  [#16](https://github.com/davimf721/KGet/pull/16)).
- **App de macOS, cola de descargas:** la app ahora muestra la cola del daemon, con las descargas añadidas por
  `kget queue add` o la extensión del navegador, y permite pausar, reanudar, cancelar y eliminar cada una. Siguen
  con la ventana cerrada, y el icono de la barra de menús muestra cuántas están en curso. Si la cola se detiene o no
  se inicia, la app dice el motivo y ofrece iniciarla.
- **App de macOS, Delete File Also** nunca borra un archivo que ya existía antes de la descarga, que en ese caso no
  descargó nada.
- **App de escritorio (Windows y Linux), Referer automático:** Settings tiene el interruptor **Send Referer
  automatically**, activado de forma predeterminada. El `Referer` automático fue una contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#13](https://github.com/davimf721/KGet/pull/13)).
- **App de macOS, actualizaciones:** KGet ahora se actualiza desde la app. Busca una versión nueva una vez al día, o en
  KGet > Check for Updates..., y tras hacer clic en Update descarga la versión nueva, la comprueba y pide reiniciar.
  Las descargas activas se pausan y continúan en la versión nueva; si algo falla, se conserva la versión actual. La
  búsqueda diaria se desactiva en Settings > General.
- **App de escritorio (Windows y Linux): actualizar KGet desde su propia ventana.** El aviso de una versión nueva tiene
  el botón **Update**: la versión nueva se descarga y se comprueba mientras sigues usando KGet, y **Restart to Update**
  hace el cambio y vuelve a abrir la app. Cuando la actualización viene de otro lugar, como el AUR, **How to Update**
  muestra el comando.
- **App de macOS, enlaces con patrón:** un enlace como `https://example.com/f[01-10].zip` abre New Download, que
  muestra cuántos archivos genera y la lista; Download los pone todos en la cola. Un interruptor descarga el enlace
  tal como está escrito. Los patrones fueron una contribución de [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **App de escritorio (Windows y Linux), enlaces con patrón:** un enlace como `https://example.com/f[01-10].zip`
  muestra cuántos archivos genera y la lista antes de empezar; Download los añade todos. Una casilla descarga el
  enlace tal como está escrito. Los patrones fueron una contribución de [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **`kget config set CLAVE VALOR`** guarda `daemon.download_dir`, `ytdlp_path` o `bandwidth.limit` en
  `config.json`, conserva el resto del archivo y avisa al daemon en marcha. Con `--json` imprime una
  línea que dice si el daemon ya sigue el ajuste o necesita reiniciarse.
- **Límite de velocidad para toda la cola:** `bandwidth.limit` vale cuando ningún perfil horario está
  en vigor y el modo de red medida está apagado. Las descargas en curso lo siguen de inmediato.
- **Repetir una descarga completada:** los programas que usan el daemon pueden pedirle (`repeat`) que descargue otra
  vez un trabajo completado con las mismas opciones y cabeceras. El primer archivo se
  conserva y el nuevo pasa a ser `nombre (1)`; con `replace: true`, el nuevo ocupa su lugar cuando
  está completo.
- **Descargar otra vez en la app de macOS:** haz clic derecho en una descarga completada de la cola. Para un archivo
  común la opción es **Download Again and Replace File**, y el archivo nuevo ocupa el lugar del primero solo cuando
  está completo. Para un video, un torrent o un modelo de IA es **Download Again**; un video que sigue en la carpeta
  no se descarga dos veces. Si la opción no aparece tras una actualización, reinicia la cola cuando la app lo ofrezca.
- **App de macOS, salir con descargas en curso:** la app ahora pregunta qué hacer: continuar en segundo
  plano, pausarlas o no salir. Si no hay nada descargando, sale al instante. Mientras se añaden enlaces a la
  cola, muestra cuántos faltan y cuántos se pierden al salir ahora. Las descargas que se ejecutan en la
  propia app se detienen y continúan cuando KGet se abre de nuevo; la pregunta avisa cuando una de
  ellas necesita que se añada otra vez su enlace, porque los datos de acceso no se guardan.
- **App de macOS, el servicio de la cola de descargas:** Settings y el panel de la barra de menús muestran si el
  servicio en segundo plano está en marcha, su versión y si lo inició otro programa, con un botón **Restart Queue**.
  Las descargas se pausan y luego continúan. Tras una actualización de la app, un servicio que sigue en la versión
  antigua se reinicia solo cuando lo inició la app y no hay nada descargando; en los demás casos, KGet ofrece
  reiniciarlo. Si lo inició otro programa, KGet pregunta antes.
- **App de macOS, tras una actualización:** la primera vez que se abre una versión nueva, la ventana lo avisa una vez,
  con **What's New**. En Settings > Downloads, las opciones de archivos comprimidos y de ISO ahora están juntas en
  **After Download**, y las rutas largas ya no cortan los botones de al lado.
- **Las apps dicen por qué un torrent está parado:** tras 15 segundos sin datos, la tarjeta de la app de Mac y de la app
  para Windows/Linux muestra el motivo y desde hace cuánto (ningún peer encontrado, ningún peer responde, esperando a
  un peer), y la última velocidad ya no se queda en pantalla. Diagnóstico de [Zaick99](https://github.com/Zaick99).

### Cambiado
- **App de escritorio (Windows y Linux):** los nombres de los botones ahora son los mismos de la app de macOS (**Show in
  Folder**, **Download Again**, **Copy Error**), **History** está en la sección Library de la barra lateral, y el texto
  pequeño se lee mejor en el tema claro.
- **La vista previa de ZIP se puede cancelar:** la nueva función `preview_zip` de la biblioteca se
  detiene enseguida cuando se activa la señal de cancelar, aunque el servidor no responda. Usa la
  vista previa, contribución de [yehia2amer](https://github.com/yehia2amer)
  ([#16](https://github.com/davimf721/KGet/pull/16)).
- **App de macOS, las descargas van a la cola:** una descarga iniciada en la app ahora entra en la cola del daemon, en
  segundo plano, con turbo, SHA-256, extracción, calidad de video y torrents como antes. Tres se ejecutan a la vez (se
  puede cambiar) y continúan con la ventana cerrada. La lista y el progreso siguen ahí cuando la app se abre de nuevo.
  Si el nombre del archivo ya existe, el nuevo se guarda como `nombre (1)`.
- Si la cola no arranca, no puede guardar en la carpeta elegida o la inició un `kget` sin soporte de torrent, la app
  descarga por su cuenta, como antes, y dice el motivo.
- **App de escritorio (Windows y Linux):** sin el daemon, la app hace 8 descargas a la vez y las demás esperan como
  Queued. Antes, todas se ejecutaban al mismo tiempo.
- **App de macOS, enlaces en la pantalla:** la lista de descargas, el historial y el aviso del portapapeles muestran
  los enlaces sin usuario ni contraseña, y **Copy URL** los copia así. Los campos de texto siguen mostrando lo que
  escribes.
- **Las listas largas llegan al daemon mucho más rápido:** un patrón de 1.000 enlaces en la interfaz
  de terminal entra en la cola en unos segundos, en vez de más de un minuto, y cada enlace nuevo ya no
  tarda más que el anterior. En nuestra prueba en un Mac, 10.000 enlaces tardaron unos 15 segundos.
- **Una descarga que no se pudo comprobar lo dice:** cuando el archivo de `--checksum-url` no se puede leer,
  el error ahora cuenta qué pasó con la descarga: guardada sin comprobar, o descartada porque volvió el
  archivo que ya existía. Antes se quedaba en la carpeta sin ningún aviso.
- **App de macOS:** los mismos nombres que en la app de Windows y Linux (**Retry**, **Download Again**, **Remove**), los
  tamaños usan la misma base que las velocidades (1 KB son 1024 bytes), por lo que Finder muestra números algo mayores,
  y una cola que no funciona aparece antes del aviso de versión nueva, lo que deja más espacio para la lista.

### Corregido
- **App de escritorio (Windows y Linux):** los nombres de archivo en chino, japonés, coreano, árabe y otras escrituras
  ya no aparecen como cuadrados; se dibujan con una fuente del sistema. Se quitaron algunos iconos que también eran
  cuadrados.
- **App de escritorio (Windows y Linux):** los filtros del historial tienen el ancho necesario para leerlos, las horas
  son las de tu zona horaria, y los nombres largos ya no tapan el estado. La ventana de inicio de sesión ya no tiene la
  altura de la app, el botón que anula el apagado está siempre a la vista, y los nombres de los enlaces magnet muestran
  espacios y no "+".
- **`--glob` y `--batch` con muchas URLs que terminan en el mismo nombre** empiezan enseguida;
  elegir los nombres tardaba más con cada URL. En macOS y Windows, los nombres que solo cambian
  en mayúsculas y minúsculas ya no comparten el mismo archivo.
- **`--preview-zip` en servidores que exigen `Referer`:** ahora envía el mismo `Referer` automático
  que las descargas (`optimization.auto_referer`; se desactiva con `--no-auto-referer`). El
  `Referer` automático es contribución de [yehia2amer](https://github.com/yehia2amer)
  ([#13](https://github.com/davimf721/KGet/pull/13)).
- **Dos descargas en la cola con el mismo nombre de archivo** ya no escriben en el mismo archivo en
  el daemon cuando las reglas inteligentes están activas o los nombres solo cambian en mayúsculas.
- **App de macOS, Delete File Also** borra solo el archivo que guardó esa descarga. Antes, una descarga sin terminar
  podía borrar un archivo más antiguo con el mismo nombre.
- **`kget update` conserva la app y las funciones que elegiste.** Un `kget-gui` copiado a mano se
  reconoce como la app, así que su actualización es el nuevo `kget-gui`, y no el `kget` de línea
  de comandos. Tras un `cargo install`, la actualización conserva las funciones con las que se
  instaló KGet, como `gui` o `torrent-native`.
- **App de escritorio (Windows y Linux), contenido cortado en el borde derecho:** el panel de la URL era más ancho que
  la ventana en cualquier tamaño; por eso **Download** y el campo SHA256 quedaban cortados, y **Tags** desaparecía en
  una ventana estrecha. El panel ahora cabe, y sus opciones pasan a una segunda línea cuando hace falta. Sin
  descargas, el mensaje vuelve a estar en el centro y muestra los cinco tipos de enlace. En la tarjeta de una
  descarga, un nombre largo ya no pasa por debajo de los botones
  ([#100](https://github.com/davimf721/KGet/issues/100)).
- **App de macOS, enlace repetido:** añadir otra vez un enlace con contraseña que aún se está descargando ya no inicia
  una segunda descarga.
- **Un checksum fallido ya no cuesta el archivo reemplazado:** cuando una descarga reemplaza un
  archivo y el checksum no coincide, o no se puede leer el archivo de checksums, el primer archivo
  vuelve, también cuando solo el servidor da el nombre. Antes se perdía.
- **Descargas con el mismo nombre:** dos enlaces con el mismo nombre de archivo, añadidos en la
  interfaz de terminal o en la app de escritorio antes de terminar el primero, escribían en el mismo
  archivo. Ahora el segundo recibe un nombre libre (`nombre (1).ext`), como en el daemon.
- **Una carpeta escrita de dos formas:** lo mismo pasaba, también en el daemon, cuando una descarga
  usaba una carpeta y la otra un enlace simbólico a ella. La primera acababa con el contenido de la otra.
- **Barra lateral en una ventana pequeña (app de escritorio, Windows y Linux):** en el tamaño mínimo de la ventana,
  Rules & Tags y Settings quedaban debajo del botón de tema y de las opciones siguientes. Ahora las secciones se
  acercan y se desplazan cuando aun así no caben.
- **`--max-peers` no hacía nada en el cliente torrent integrado:** ahora limita los peers de cada torrent. Sin él, el
  límite sigue en 128. El `max_peers` de 50 que versiones antiguas guardaron en `config.json` no cuenta como elección.
- **Peers de torrent por IPv6:** el cliente integrado ahora acepta conexiones también por IPv6, no solo por IPv4.
- **Enlaces magnet parados en 0%:** un peer que estaba ocupado cuando KGet pedía la lista de archivos nunca se volvía
  a consultar, y la descarga esperaba para siempre. Ahora KGet pregunta otra vez, hasta cuatro veces, y tras 5 minutos
  sin respuesta termina con un error claro. Contribución de [Zaick99](https://github.com/Zaick99).
- **Dos torrents a la vez:** todos los torrents querían el puerto 6881, y el segundo fallaba. Ahora KGet usa el primer
  puerto libre de 6881 a 6889 y, después, cualquiera libre. El puerto elegido en los ajustes sigue siendo el único
  usado. Contribución de [Zaick99](https://github.com/Zaick99).
- **Torrents que se paran y no siguen:** cuando un peer dejaba de enviar a mitad, o tardaba más de 10 segundos en
  responder, la descarga podía quedarse en 0 B/s. Ahora KGet espera más su turno, se conecta otra vez cuando es seguro
  y dice por qué espera (`stall` en el evento `torrent_stats` de `--jsonl`, y en la interfaz de terminal).
  Diagnóstico de [Zaick99](https://github.com/Zaick99).
- **App de macOS, nombre del archivo:** cuando una descarga empieza con otro nombre de archivo,
  como `archivo (1).zip`, porque el suyo está ocupado, la lista muestra el archivo correcto al
  momento. Podía mostrar el archivo de la otra descarga hasta que la nueva se pausaba o terminaba.
- **App de macOS:** Esc en la pregunta sobre quitar una descarga ahora solo cancela; antes podía quitarla de la lista.
  Un error largo se puede leer entero (apunta a él), seleccionar y copiar (**Copy Error** en el menú), el panel de la
  barra de menús muestra el avance de un checksum, y una descarga fallida en el historial ya no dice "Zero KB".
- **Una descarga podía reemplazar el archivo de otra, también en las versiones 1.8.0 a 1.9.3:** ocurría en la cola en
  segundo plano, con dos enlaces que tienen el mismo nombre de archivo: pausar la primera, dejar que la segunda
  termine y reanudar la primera, que se escribía sobre el archivo de la segunda. Si hiciste esto, revisa esos
  archivos. Ahora una descarga en pausa conserva su nombre, dos programas que añaden descargas a la vez nunca reciben
  el mismo, y una descarga HTTP, FTP, SFTP o WebDAV no toca el archivo que ya está allí, salvo que sea el suyo o que
  se haya pedido reemplazarlo. En una cola guardada por una versión anterior, una descarga que encuentra en el disco
  un archivo con su nombre recibe otro nombre. Queda un caso raro para la 1.10.1: un archivo que otro programa crea
  con el mismo nombre casi en el instante en que KGet da a la descarga su nombre final todavía se reemplaza. También
  puede reemplazarse uno escrito allí después de que la descarga empezara, si el servicio en segundo plano se mata
  mientras la descarga todavía se está conectando.
- **Con una regla inteligente que elige la carpeta, una descarga turbo, FTP o SFTP podía reemplazar un archivo que ya
  estaba allí, también en las versiones 1.8.0 a 1.9.3:** ocurría en la cola en segundo plano, sin pausa ni fallo,
  cuando la carpeta tenía un archivo con el mismo nombre. Con una suma de verificación incorrecta, el archivo antiguo
  podía borrarse. Si usas reglas que eligen la carpeta, revisa esos archivos. Ahora la descarga recibe un nombre
  libre, como `archivo (1).zip`, como ya hacía la descarga HTTP simple. Lo mismo vale para un duplicado guardado como
  enlace y para quien usa la biblioteca con `OverwritePolicy::Rename`.
- **Dos descargas con el mismo nombre de archivo a la vez podían mezclar sus datos, también en las versiones 1.8.0 a
  1.9.3:** ocurría en la cola en segundo plano, con una regla inteligente que elige la carpeta y descargas HTTP
  simples: las dos escribían en un solo archivo parcial, así que una terminaba como completada con el contenido
  equivocado y la otra fallaba. Si hiciste esto, descarga esos archivos de nuevo. Ahora la cola reserva el nombre
  antes de escribir nada, también cuando lo da el servidor.
- **Un archivo de FTP o SFTP podía recibir datos de otro, también en las versiones 1.8.0 a 1.9.3:** cuando una descarga
  se cancelaba o fallaba a medias, otra con el mismo nombre de archivo, de otro servidor, podía seguir desde su archivo
  parcial y terminar como completada, con el contenido equivocado. Ocurría si la segunda se pausaba, o el servicio en
  segundo plano se reiniciaba, antes de que empezara; con una regla inteligente que elige la carpeta, podía ocurrir sin
  ninguna pausa. Si esto pudo ocurrirte, compara la suma de verificación (checksum) del archivo con la que publica el
  sitio, o descárgalo de nuevo. Una descarga que aún no escribió nada ahora siempre empieza desde el principio, y una
  cancelada o fallida conserva su nombre mientras exista su archivo parcial.

### Seguridad
- **Ocultar secretos en los enlaces, en las apps:** una opción en **Privacy**, activada por defecto. Una descarga cuyo
  enlace se guardó sin su secreto queda marcada en el historial, y **Download Again** dice por qué necesita el enlace y
  ofrece **Paste Link**. Tras la actualización, las apps dicen una vez cuántos enlaces antiguos se limpiaron. Activar
  la opción pide confirmación, porque limpia los enlaces guardados en el momento, sin vuelta atrás.
- **Los secretos de los enlaces se ocultan en todo:** KGet muestra y guarda `***` en lugar de un token, firma, clave o
  contraseña del enlace (`?token=...`, `?X-Amz-Signature=...`) en mensajes, eventos `--jsonl`, registros, títulos y en
  el historial. La descarga usa el enlace completo. Un enlace guardado así no se puede volver a descargar desde el
  historial, por seguridad: KGet lo dice, y copias el enlace del sitio otra vez. La opción es
  `privacy.hide_link_secrets`, activada por defecto.
- **Las contraseñas escritas en el modo interactivo no se guardan:** `repl_history.txt`, con los comandos para las
  flechas del teclado, ya no conserva la contraseña ni el secreto de un enlace.
- **Linux, D-Bus:** con un mensaje D-Bus mal formado, otro programa del mismo usuario podía cortar el acceso de KGet a
  las contraseñas guardadas en el sistema, y el de la app de escritorio a las notificaciones (RUSTSEC-2026-0724). Los
  dos usos ahora tienen una versión corregida de la biblioteca `zbus`. El icono de la bandeja y el soporte para lectores
  de pantalla de la app de escritorio aún esperan una.

### Desarrollo
- **El CI ya no descarga los schemas de winget y Scoop para comprobar los manifiestos:** están en
  `packaging/schemas/`, y una caída del servidor de archivos de GitHub no hace fallar el job.
  `scripts/package-schemas.sh` los comprueba y actualiza.
- El contrato en `tests/contract/` tiene los eventos, campos y códigos de error nuevos de esta versión, y las pruebas
  ahora fallan cuando se añade un evento o un campo a `--jsonl` o a una descarga de la cola sin incluirlo en la lista.
- `mobile/ios/run-device.sh`: compila la pequeña app de iPhone de los bindings, la instala en un iPhone
  conectado por cable, con un Apple ID gratuito, y dice en portugués lo que falta. Ahora con un proyecto de Xcode.
- `mobile/ios`: la app de iPhone más pequeña sobre los bindings de `kget-ffi`, con un script que la compila,
  descarga un archivo en el simulador de iOS y lo compara. Su README lista lo que aún falta en los bindings.
- Pruebas de contrato para `--jsonl` y el daemon: quitar, renombrar o cambiar el tipo de un campo o método que usan
  las aplicaciones ahora hace fallar las pruebas; añadir uno no. La lista está en `tests/contract/`.
- La respuesta `version` del daemon tiene un campo nuevo, `torrent_native`.
- **JSONL y daemon:** el evento `saved` y un trabajo en las respuestas del daemon tienen un campo nuevo,
  `kept_existing`: verdadero cuando el archivo ya existía antes del trabajo, que no descargó nada.
- El CI ejecuta las pruebas unitarias de la feature `torrent-native` y falla si alguna abre algo con el sistema.
- **Actualizar la app abierta en Windows y Linux:** `kget::app_update` ahora funciona en todos los
  sistemas. `support()` dice si la app puede actualizar esta instalación o qué comando mostrar,
  `start()` hace la actualización con los mismos eventos que en macOS, y `last_result()` le cuenta
  a la app que se abre después cómo terminó. Nuevos códigos de `error`: `update_no_permission`,
  `update_bad_checksum` y `update_no_pkexec`.
- `release.sh` se detiene cuando `SECURITY.md` no indica como compatible la versión que se va a publicar.
- Pruebas de contrato para los mensajes entre la extensión del navegador y `kget native-host`; las pruebas de la
  extensión usan la misma lista, en `tests/contract/native-host-v1.json`.

### Notas de actualización
- **Lee antes de actualizar: los enlaces antiguos del historial se limpian, y no se puede deshacer.** La primera vez
  que esta versión abre el historial, quita los secretos (tokens, firmas, claves, contraseñas) de los enlaces ya
  guardados: en `history.db`, `history.json.bak`, `history.json.corrupt`, las descargas completadas y el registro del
  daemon, y los comandos escritos en el modo interactivo (`repl_history.txt`). El motivo es que quien leyera esos
  archivos podría usar los enlaces. Un elemento antiguo cuyo enlace necesita su secreto ya no se puede volver a
  descargar desde el historial. No queda copia, porque tendría los secretos. KGet avisa una vez de cuántos enlaces
  limpió. **Las descargas que fallaron o se cancelaron también se limpian**, si solo están en el historial: termínalas
  antes de actualizar, o copia sus enlaces. Los enlaces sin secreto y las descargas que siguen en una cola no cambian.
- **Para conservar los enlaces antiguos, desactiva la opción antes de actualizar.** Cierra KGet, detén el daemon
  (`kget daemon stop`) y pon `"privacy": {"hide_link_secrets": false}` dentro de las llaves de fuera de `config.json`,
  con una coma antes de la siguiente opción (sin ella, KGet ignora el archivo entero). El archivo es
  `~/Library/Application Support/kget/config.json` en macOS, `~/.config/kget/config.json` en Linux y
  `%APPDATA%\kget\config.json` en Windows; si no existe, créalo con `{"privacy": {"hide_link_secrets": false}}`. Copia
  los nombres exactamente; si KGet encuentra un nombre parecido, o este en otro lugar, no limpia nada hasta que lo
  corrijas. Actualiza enseguida: KGet 1.9 no conoce esta opción, y `--save-config` o el `config set` del modo
  interactivo escriben el archivo sin ella. Después de actualizar, `kget config set privacy.hide_link_secrets false`
  hace lo mismo, pero solo para los enlaces nuevos.
- **Revisa tus archivos si usaste la cola en segundo plano en las versiones 1.8.0 a 1.9.3.** En los casos de
  abajo, un archivo podía perderse o terminar con el contenido equivocado, y KGet no avisaba:
  - **Reglas que eligen la carpeta:** una descarga turbo, FTP o SFTP podía reemplazar un archivo con el mismo nombre
    que ya estaba en esa carpeta, incluso uno que no vino de KGet. Con una suma de verificación incorrecta, el archivo
    antiguo podía borrarse.
  - **Reglas que eligen la carpeta, dos descargas a la vez:** dos descargas HTTP simples con el mismo nombre de archivo
    podían mezclar sus datos. Una terminaba como completada con el contenido equivocado, y la otra fallaba.
  - **Una descarga en pausa:** al reanudarla, podía reemplazar el archivo terminado de otra con el mismo nombre de
    archivo.
  - **Una descarga FTP o SFTP:** podía seguir desde el archivo parcial de otra con el mismo nombre de archivo que se
    canceló o falló, y terminar como completada con el contenido equivocado. Ocurría si la descarga se pausaba, o el
    servicio en segundo plano se reiniciaba, antes de que empezara. Con reglas que eligen la carpeta, podía ocurrir sin
    ninguna pausa.

  Esta versión corrige todos ellos, pero no recupera ni repara esos archivos. Para comprobar un archivo, compara su
  suma de verificación (checksum) con la que publica el sitio, si la hay; si no la hay, o si es distinta, descarga el
  archivo de nuevo. Un archivo que fue reemplazado solo vuelve con una nueva descarga o una copia de seguridad. Quedan
  dos casos raros para la 1.10.1. Un archivo con el mismo nombre todavía puede reemplazarse si otro programa lo crea
  casi en el instante en que KGet da a la descarga su nombre final, o si se escribe allí después de que la descarga
  empezara y el servicio en segundo plano se mata mientras la descarga todavía se está conectando. Los detalles están
  en Corregido.
- **Reglas que ejecutan un comando:** `{url}` lleva ahora `***` en lugar del secreto del enlace. Un script que lo
  usaba para descargar el archivo otra vez necesita el enlace de otro lugar, o la opción desactivada.
- **Apps de escritorio:** la 1.9.3 todavía no se actualiza desde su propia ventana, así que instala esta versión a mano
  una vez. En macOS, descarga el DMG y arrastra KGet a Aplicaciones. En Windows y Linux, descarga el archivo de tu
  sistema o ejecuta `kget update`. Las próximas versiones llegan desde la ventana de la app.
- **Daemon:** si usas `kget daemon`, reinícialo después de actualizar: `kget daemon stop` y luego `kget daemon`. Un
  daemon que sigue con la 1.9 continúa guardando enlaces completos en el historial.
- **Biblioteca (rompe código):** `Config`, `TorrentConfig`, `BandwidthConfig`, `TorrentStats`, `JobInfo`,
  `HistoryEntry` y `cli::DoctorBandwidth` tienen campos públicos nuevos, y `JsonEvent::Saved` también
  (`kept_existing`). En `JobInfo`, el que dice qué archivo puede reemplazar el trabajo es `replaces`; usa `None` si lo
  creas a mano. El código que crea uno de ellos campo por campo, o que usa `Saved` en un `match` sin `..`, ya no
  compila. `KgetError` tiene una variante nueva, `LinkSecretRemoved`, y `UpdateEvent` también, `UpdateReady`: un
  `match` sobre ellos sin una rama `_` tampoco compila ya.

## [1.9.3] - 2026-12-26

**Actualización de seguridad: todos deben actualizar.** Corrige dos fallos, descritos en Seguridad, más abajo:
KGet mostraba y guardaba la contraseña de una URL como `https://usuario:clave@host/archivo` (si usaste una así, cambia
esa contraseña) y, con `--hf-cache`, un servidor malicioso podía crear o borrar archivos fuera de la caché.
En Windows con Scoop, si vienes de la 1.9.1 o la 1.9.2, ejecuta `scoop update kget` en lugar de `kget update`.
Si usas `kget daemon`, reinícialo después de actualizar: `kget daemon stop` y luego `kget daemon`.

### Corregido
- **`kget update` con Scoop:** desde PowerShell 7, decía que la actualización seguía en una ventana nueva, pero Scoop se
  detenía allí con "Hash check failed!" y quedaba la versión antigua. En 1.9.1 y 1.9.2, ejecuta `scoop update kget`.
- **App de escritorio (Linux y Windows):** un nombre largo de archivo o carpeta con acentos, o en
  otro alfabeto, podía cerrar la ventana. Ahora el corte respeta los caracteres.
- **Modo interactivo:** un comando desconocido como `não`, o Tab después de un espacio de no
  separación, ya no cierra `kget --interactive` con un error.
- **Hugging Face:** un nombre de revisión en otro alfabeto ya no cierra la
  descarga y, en la biblioteca, `HfRef::parse` devuelve un error para un texto así en vez de un panic.
- **Daemon:** un mensaje de error con un enlace justo después de comillas curvas o de una letra con
  acento hacía que el daemon dejara de guardar la cola, y las descargas siguientes se perdían si se
  cerraba a la fuerza.

### Seguridad
- **Las contraseñas en URL se mostraban y se guardaban:** el usuario y la contraseña de una URL como
  `https://usuario:clave@host/archivo` se repetían en los mensajes de error (un inicio de sesión rechazado, por
  ejemplo), en la terminal, en `--jsonl`, en los errores del daemon y del historial de descargas, en el archivo
  `.kget` de una descarga parcial y en el progreso que el servidor MCP envía a un agente de IA. Ahora quedan fuera de
  todo eso. Solo afecta a quien escribió una contraseña dentro de una URL.
- **Lo que esta versión limpia:** el historial de descargas (`history.db`), la primera vez que se abre, y las
  descargas completadas de la cola del daemon (`jobs.db`), cuando el daemon se inicia.
- **Lo que no puede limpiar:** registros y salidas de terminal guardados, el historial de tu shell, copias de
  seguridad, un historial dañado guardado como `history.db.corrupt` y lo que un agente de IA ya recibió. El archivo
  `.kget` de una descarga parcial antigua solo se limpia cuando la descarga se reanuda; si renunciaste a ella, borra
  los archivos `.part` y `.kget`. Los elementos en cola, en pausa, fallidos o cancelados conservan la contraseña en
  `jobs.db`, porque la necesitan para volver a empezar; `kget queue cancel <id>` (si aún no terminó) y
  `kget queue remove <id>` la borran. Si una contraseña tuya estuvo en una URL, cámbiala.
- **`daemon.log` y `daemon.log.1` antiguos:** también pueden tener contraseñas, y esta versión no los limpia. Si usaste
  una contraseña en una URL con el daemon, detenlo, borra los dos archivos y cambia la contraseña.
- **Descargas sin terminar de la app de escritorio (Linux y Windows):** los nombres y los textos de error guardados en
  `gui-downloads.json` por la 1.9.0 a la 1.9.2 pueden tener una contraseña. Se limpian cuando la ventana se abre con
  el daemon apagado.
- **`--hf-cache` con un servidor malicioso:** KGet usaba el id de commit enviado por el servidor de Hugging Face como
  nombre de carpeta, sin comprobarlo. Un servidor malicioso podía hacer que KGet creara o borrara archivos fuera de la
  caché y, en Windows o en un sistema de archivos sin enlaces simbólicos, escribiera un archivo con el contenido que
  quisiera. Afecta de la 1.8.0 a la 1.9.2, solo con `--hf-cache` (o `hf_cache` en el daemon y la biblioteca), e
  importa más si `HF_ENDPOINT` o `KGET_HF_ENDPOINT` apunta a un espejo que no controlas. Ahora el id tiene que ser un
  id de commit real.

### Desarrollo
- El CI ejecuta un `kget update` real en Windows: de la 1.9.1 a la última release, con un `kget.exe` suelto, el `.msi` y
  Scoop, tanto con la 1.9.1 publicada como con el código del pull request.

## [1.9.2] - 2026-12-25

### Añadido
- **`Referer` automático:** las descargas de archivos por HTTP y HTTPS envían el origen de
  la URL (`scheme://host[:port]/`) como `Referer`, para los espejos que rechazan peticiones
  sin él. Un `Referer` indicado con `-H` tiene prioridad; `--no-auto-referer` o
  `optimization.auto_referer: false` lo desactiva.
  Contribución de [yehia2amer](https://github.com/yehia2amer) ([#13](https://github.com/davimf721/KGet/pull/13)).
- **Extensión del navegador, detección de medios:** desactivada por defecto. Al activarla (con
  acceso a los sitios concedido), la ventana lista los archivos de vídeo y audio de la página
  con un botón de descarga que envía la página como referrer. Los streams `blob:` no aparecen.
  Contribución de [yehia2amer](https://github.com/yehia2amer) ([#19](https://github.com/davimf721/KGet/pull/19)).
- **Patrones en URLs:** con `--glob`, `[01-10]`, `[a-z]`, `[1-9:2]` y `{us,eu}` en URLs http,
  https, ftp y sftp se convierten en varias descargas, también en archivos de `--batch`. Más
  de 10000 URLs es un error antes de descargar nada; `\[` y `\{` representan corchetes y llaves
  literales.
  Contribución de [yehia2amer](https://github.com/yehia2amer) ([#14](https://github.com/davimf721/KGet/pull/14)).
- **Vista previa de ZIP:** `kget --preview-zip <URL|archivo>` lista los archivos de un ZIP,
  también ZIP64, leyendo solo su directorio central (peticiones HTTP `Range` para archivos
  remotos). Con `--jsonl`, imprime un evento `zip_preview`.
  Contribución de [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).

### Cambiado
- **`kget update` pregunta antes de reemplazar un binario suelto:** un `kget` copiado a mano
  solo se reemplaza tras una confirmación en la terminal. `--yes` (`-y`) omite la pregunta; sin
  terminal, o con `--jsonl`, no se reemplaza nada sin `--yes`.

### Corregido
- **El progreso del torrent ya no muestra 100% mientras se comprueban los archivos:** la barra,
  los eventos de `--jsonl` y la línea `PROGRESS:` se quedan en 0%, con el estado
  "Checking files...", hasta que empieza la descarga. En la app de escritorio, la barra podía
  quedarse en 100% hasta el final.
- **Error claro cuando `-O` es un archivo existente y hay varias URL** (`--glob`, `--batch`):
  indica cuál es el archivo y que ahí `-O` es una carpeta.
- **`--preview-zip` con servidores que responden 416 o 304:** los archivos pequeños en
  servidores como WEBrick, que rechazan un rango mayor que el archivo, también se listan.
- **Extensión del navegador, detección de medios:** la ventana lee la lista de medios detectados al abrirse y cuando
  la lista cambia, y ya no en cada evento de progreso de una descarga. Un script de detección registrado por otra
  versión de la extensión ahora se reemplaza.
- **Extensión del navegador:** la ventana se reconecta cuando el navegador detiene el script de fondo de la extensión.

### Seguridad
- **Una redirección ya no revela la URL anterior:** cuando un servidor enviaba la descarga a
  otro host, ese host recibía la URL anterior completa como `Referer`, incluso con un token en
  la query. Ahora recibe como máximo el origen (`scheme://host[:port]/`), también de un
  `Referer` indicado con `-H`, y nada cuando la redirección va de `https` a `http`.

### Desarrollo
- El workflow de release actualiza por sí solo el bucket de Scoop (`davimf721/scoop-kget`) después de la release en
  GitHub, como el tap de Homebrew. Necesita el secreto `SCOOP_BUCKET_TOKEN` (ver `packaging/README.md`); sin él, el
  paso se omite con un aviso.
- El CI y el workflow de release descargan los contenedores de Ubuntu 22.04 y Arch Linux de `mirror.gcr.io`, la caché de
  Docker Hub mantenida por Google (mismos digests), en lugar de `public.ecr.aws`, cuya cuota para descargas anónimas
  hacía fallar jobs con "Data limit exceeded".

## [1.9.1] - 2026-12-18

### Añadido
- **`kget update`:** actualiza KGet de la forma en que se instaló. Homebrew, Scoop y `cargo install` ejecutan su
  propia actualización; winget se usa cuando tiene el paquete, si no se descarga y abre el `.msi`; el `.deb` se
  instala con `sudo apt-get`; un AppImage, la app de macOS y un binario copiado a mano se reemplazan en su lugar, y la
  versión antigua se borra. Cada archivo descargado se verifica antes con el `SHA256SUMS` de la release.
  `kget update --check` solo muestra lo que haría; `--jsonl` emite eventos. Una copia que no instaló (un build en
  `target/`, Nix, un paquete rpm, Scoop global, un `kget` dentro del AppImage o la app de otro programa) se deja como
  está, con lo que hay que ejecutar en su lugar.
- **Instalar en Windows con Scoop:** `scoop bucket add kget https://github.com/davimf721/scoop-kget` y después
  `scoop install kget` instalan el comando `kget` y la app de escritorio (menú Inicio, en Scoop Apps). Los enlaces
  `kget://` no se registran. Un paquete de winget (`winget install davimf721.KGet`, el MSI con los enlaces `kget://`)
  está en revisión en microsoft/winget-pkgs#509773.

### Cambiado
- **Elección de archivos del torrent:** el README y la guía de la app explican por qué un archivo que quedó fuera con
  `--select` (o **Choose files...**) puede aparecer igual con su tamaño completo: la pieza que comparte con un archivo
  elegido se escribe en él. Ocupa solo esa pieza en disco en APFS, ext4, Btrfs y NTFS, y su tamaño completo en exFAT,
  FAT32 o HFS+.

### Corregido
- **Videos desde la app de macOS:** abierta desde el Finder, la app encontraba yt-dlp pero no ffmpeg, así que el
  video llegaba en dos archivos (imagen y sonido) y KGet informaba un archivo que no existía. Ahora KGet busca ffmpeg
  en la carpeta de yt-dlp y en los mismos lugares que yt-dlp, y se lo pasa. Sin ffmpeg, descarga un formato que viene
  en un solo archivo y lo avisa, y `kget --doctor` muestra dónde está ffmpeg. Una descarga que informa un archivo
  inexistente ahora falla con el motivo.
- **Aviso de la instalación con Scoop:** decía que la extensión del navegador usa enlaces `kget://`. La extensión usa
  native messaging; el aviso ahora indica ejecutar `kget native-host install` para ella.
- **Torrents:** el cliente integrado podía decir "Download complete" antes de descargar nada, justo después de revisar
  los archivos que ya estaban en el disco, dejando vacíos los archivos elegidos. Ahora un torrent solo cuenta como
  terminado cuando librqbit pasó esa revisión y los archivos elegidos están completos.

## [1.9.0] - 2026-12-17

### Añadido
- **App de escritorio para Linux y Windows en cada versión:** `kget-<versión>-linux-x64-gui` (con un `.tar.gz`) y
  `kget-<versión>-windows-x64-gui.exe` (con un `.zip`). Es un ejecutable aparte, `kget-gui`, así que las descargas de
  la CLI mantienen su tamaño. En Windows se abre sin ventana de consola. La versión de Linux funciona en Ubuntu 22.04,
  Debian 12 o más recientes (x86_64, X11 o Wayland); el selector de carpetas usa xdg-desktop-portal (o `zenity`), y los
  cuadros de error necesitan `zenity`.
- `kget-gui <url>` se abre con la URL ya escrita, lo que también sirve al soltar un archivo sobre la app. Los errores
  al abrir, incluido un argumento inválido, aparecen en un cuadro de diálogo.
- Compilar con `--features gui` ahora también genera `kget-gui`; `kget --gui` sigue funcionando.
- **Instalador para Windows:** `KGet-<versión>-windows-x64.msi` instala KGet en Archivos de programa con un acceso
  directo en el menú Inicio, añade `kget` al PATH (opcional, activado por defecto), registra los enlaces `kget://` y se
  desinstala desde Aplicaciones instaladas. Todavía no tiene firma digital, así que SmartScreen puede pedir
  confirmación.
- `kget-gui` acepta enlaces `kget://download?url=<URL codificada>` y `kget://host/ruta`, los mismos que lee la app de
  macOS, y escribe la URL a la que apuntan.
- **Paquetes de Linux en cada versión:** `KGet-<versión>-x86_64.AppImage` funciona en cualquier distribución x86_64 con
  glibc 2.35 o más reciente (basta `chmod +x` y abrirlo), y `kget_<versión>_amd64.deb` instala `kget` y `kget-gui` en
  Debian 12, Ubuntu 22.04 y más recientes, con entrada en el menú de aplicaciones, el icono de KGet y los enlaces
  `kget://`. El `.deb` declara las bibliotecas que carga la app (X11, Wayland, xkbcommon, OpenGL) y recomienda `zenity`.
- **Icono en la bandeja para la app de escritorio en Linux y Windows:** su menú muestra cuántas descargas están
  activas y ofrece Open KGet, Pause All y Quit KGet; un clic izquierdo abre la ventana. Las descargas en pausa muestran
  un botón Resume que continúa desde el archivo parcial.
- Cerrar la ventana deja KGet funcionando en la bandeja, y las descargas siguen. En Linux esto necesita un host de
  bandeja (KDE, Xfce, Cinnamon, MATE y el GNOME de Ubuntu lo tienen); en GNOME sin la extensión AppIndicator, cerrar la
  ventana cierra KGet como antes. La bandeja de Linux no necesita GTK ni libappindicator. macOS no cambia.
- **Notificaciones** cuando una descarga termina o falla, también con la ventana cerrada.
- **Una sola app por usuario:** abrir KGet otra vez (menú, archivo .desktop, un enlace) muestra la ventana de la app
  que ya está abierta en lugar de iniciar otra, y le pasa la URL con la que se abrió.
- `kget-gui --doctor` muestra el mismo diagnóstico que `kget --doctor`.
- **Descargar KGet** al principio del README y de las notas de la release: una fila por sistema con el archivo que
  hay que bajar (DMG de macOS, instalador de Windows, AppImage o .deb de Linux, línea de comandos) y cómo instalarlo.
  Cada release también incluye `KGet-macOS.dmg`, `KGet-windows-x64.msi`, `KGet-x86_64.AppImage` y `kget_amd64.deb`,
  copias sin la versión en el nombre, así que los enlaces del README (`releases/latest/download/...`) abren siempre la
  última versión.
- **Descargas programadas en la cola del daemon:** `kget queue add <url> --at "HH:MM"` (la próxima vez que el reloj
  marque esa hora) o `--at "2026-12-20 03:00"` (hora local). El daemon guarda el trabajo y lo inicia a esa hora,
  incluso con la terminal cerrada. La hora sobrevive a un reinicio del daemon y el trabajo nunca empieza antes de
  tiempo. Si cancelas el trabajo antes de la hora, nunca empieza. `kget queue list` muestra los trabajos programados
  como `scheduled`, con su hora de inicio.
- Una fecha completa en el pasado se rechaza. Cuando la hora programada pasa con el daemon detenido, el trabajo empieza
  en cuanto el daemon vuelve a arrancar.
- **Protocolo del daemon:** `submit` acepta `scheduled_at` (segundos Unix) y cada snapshot de trabajo tiene el campo
  `scheduled_at` (`null` si no está programado). Un trabajo en espera sigue en el estado `queued`, así que los clientes
  existentes siguen funcionando. `submit` rechaza una hora más de 60 segundos en el pasado o más de un año por delante.
- **MCP:** la herramienta `download` acepta `start_at` (`HH:MM`, `YYYY-MM-DD HH:MM` o RFC 3339) y los resultados de
  trabajo incluyen `scheduled_at`. La programación necesita el daemon: sin él, `start_at` se rechaza, porque la
  programación se perdería al terminar la sesión.
- **Perfiles de ancho de banda por horario:** `bandwidth.profiles` en `config.json` define un límite global para toda
  la cola por franja de hora local, por ejemplo 2 MiB/s de 08:00 a 18:00 y sin límite el resto del día. Una franja
  puede pasar la medianoche (`23:00` a `06:00`). Cuando las franjas se superponen, gana el límite más bajo. El daemon
  cambia de franja a la hora, y las descargas en curso cambian de velocidad sin reiniciarse. Se aplica a HTTP(S)
  (también `-a`, `hf://` y `ollama://`), FTP y SFTP; los torrents y yt-dlp no se limitan.
- **Modo red medida:** `kget queue throttle on` limita toda la cola (256 KiB/s por defecto, o `--limit 500K`),
  `kget queue throttle on --pause` pausa la cola, y `kget queue throttle off` reanuda los trabajos que pausó. El modo
  tiene prioridad sobre los perfiles y sobrevive a un reinicio del daemon.
- `kget queue list` y `kget --doctor` muestran el perfil vigente y el modo red medida. `--doctor` también señala horas
  inválidas en los perfiles.
- **Protocolo del daemon:** nuevos métodos `throttle.get` y `throttle.set`. Un trabajo pausado por el modo red medida
  tiene `metered_pause: true` en su snapshot. Los métodos y campos existentes no cambian.
- `kget --via-daemon --at "HH:MM"` entrega la programación al daemon en lugar de esperar en la terminal, así que
  cerrarla ya no pierde la descarga. Sigue el job hasta el final con los mismos códigos de salida; el primer Ctrl+C
  deja de seguirlo y el job queda programado (`kget queue list`, `kget queue cancel <id>`).
- `kget --at` sin `--via-daemon` sigue esperando en la terminal; cuando hay un daemon en marcha, muestra una
  sugerencia para usar `--via-daemon`.
- La interfaz de terminal (`kget tui`) muestra un job programado como `scheduled`, con su hora de inicio en la lista
  y en los detalles.
- **kget-ffi:** `JobSnapshot` tiene `scheduled_at`, así que las apps nativas pueden mostrar cuándo empieza un job de
  la cola.
- **La app de escritorio usa la cola del daemon:** cuando `kget daemon` está en marcha, la app de escritorio envía sus
  descargas allí, así que siguen después de cerrar la ventana y la app, y vuelven a la lista al abrir la app otra vez
  (también las añadidas con `kget queue add`). Sin daemon, la app ejecuta las descargas ella misma, como antes. La
  barra lateral dice cuál se usa, y la app avisa cuando la carpeta elegida queda fuera de la carpeta del daemon.
- **Descargas programadas en la app de escritorio:** el campo "Start" acepta `03:00` (la próxima vez que el reloj
  marque esa hora) o una fecha y hora; la tarjeta muestra cuándo empieza la descarga. Resume y Retry conservan esa
  hora. Con daemon, la hora sobrevive a un reinicio.
- **Ancho de banda en la app de escritorio:** la barra lateral muestra el límite vigente, su perfil horario y cuándo
  cambia, y un interruptor "Metered network" (lo guarda el daemon; sin daemon dura mientras la app esté abierta).
- **Pestaña de historial en la app de escritorio:** busca y filtra `history.db` con los mismos filtros que
  `kget --history` (texto, estado, orden, tipo o extensiones, dominio, protocolo, etiquetas, desde y hasta, p. ej.
  `7d`), y cada entrada se puede abrir, mostrar en su carpeta, descargar de nuevo o quitar del historial (el archivo
  se queda).
- **App de escritorio, soltar y pegar:** soltar en la ventana un archivo `.torrent`, `.meta4` o `.metalink`, o un
  archivo de enlace (`.url`, `.desktop`, `.webloc` o un archivo de texto con un enlace), rellena el campo de URL.
  Ctrl+V en cualquier parte fuera de un campo de texto hace lo mismo con un enlace copiado. Soltar funciona en Windows
  y en Linux con X11. Los enlaces arrastrados directamente desde un navegador no llegan en Linux ni en Windows, y en
  Wayland ningún archivo soltado llega a la app (un límite de la biblioteca de ventanas); ahí usa Ctrl+V o el monitor
  del portapapeles.
- **Monitor del portapapeles en la app de escritorio:** "Suggest copied links" en la barra lateral ofrece descargar
  los enlaces copiados mientras KGet está abierto. Viene desactivado y se guarda como `gui.clipboard_monitor` en la
  configuración.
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
- **JSONL para descargas por el daemon:** `kget --via-daemon --jsonl` (con o sin `--at`) ahora imprime los eventos
  de la descarga (`started`, `progress`, `saved`, `completed`, `error`, ...) con el mismo formato que una descarga
  local, más dos eventos nuevos: `queued` (primera línea, con el `job_id` del daemon y el `scheduled_at`) y
  `detached` (última línea cuando Ctrl+C deja de seguirla, con el `state` del job). Antes, no imprimía nada. El
  protocolo sigue siendo `"v":1`.
- **El daemon aplica los cambios de configuración sin reiniciar:** `kget daemon reload` hace que el daemon en ejecución
  vuelva a leer `config.json` (reglas, etiquetas, límites de ancho de banda y perfiles) para los trabajos que inicie a
  partir de entonces; los trabajos en curso continúan. `kget --rules add/remove/enable/disable` y la pestaña Rules &
  Tags de la app de escritorio ya lo hacen cuando hay un daemon en ejecución. Un `config.json` vacío o que no se puede
  leer se rechaza y el daemon mantiene su configuración actual, y `kget --rules` ya no guarda encima de un archivo así.
  Para los clientes, el daemon tiene un nuevo método `config.reload` (versión 1 del protocolo, aditivo).
- **La app de escritorio acepta todo enlace que acepta la CLI:** `hf://`, `ollama://` y páginas de video se pueden
  añadir desde el formulario. Un enlace que el motor no puede descargar ahora falla en su tarjeta con el motivo, en
  vez de ser rechazado por el formulario.
- **La app de escritorio muestra el error completo:** al pasar el ratón sobre el error de una tarjeta se ve entero, y
  un botón Copy error lo copia.
- **Configuración en la app de escritorio:** una pestaña Settings define el proxy (tipo, host, puerto, usuario), el
  límite de velocidad, las conexiones por descarga, el puerto del torrent y la carpeta de descargas. Se guardan en
  `config.json`, como lo hace `kget --save-config`; la contraseña del proxy va al llavero del sistema, nunca al
  archivo. Guardar se rechaza, y la pestaña se recarga, cuando `config.json` cambió fuera de la app desde que la
  pestaña lo leyó. Con el daemon, la pestaña avisa que hay que reiniciarlo para usar la nueva configuración.
- La app de escritorio recuerda la carpeta de descargas: la elegida con Browse o en Settings se guarda como
  `gui.download_dir` y se usa en el próximo inicio. Sin ella, la app empieza en `daemon.download_dir`, si no en la
  carpeta Descargas del sistema.
- **Las descargas sin terminar vuelven en la app de escritorio:** cuando las descargas se ejecutan en la app (sin
  daemon), las que no terminaron se guardan en `gui-downloads.json` en la carpeta de configuración y vuelven a la
  lista en el próximo inicio. Resume o Retry continúa cada una desde su archivo parcial. La lista nunca guarda
  contraseñas, y los trabajos del daemon quedan en la cola del propio daemon.
- **Inicio de sesión desde la app de escritorio:** cuando un servidor FTP, SFTP, WebDAV o HTTP rechaza el inicio de
  sesión, la app pide usuario y contraseña y vuelve a empezar la descarga con ellos. La contraseña se puede guardar
  en el llavero del sistema, con el mismo nombre que usa `kget --credentials add`, así que también se ofrecen las
  contraseñas guardadas por la CLI. Una contraseña nueva se guarda solo cuando el servidor la acepta.
- `--jsonl` y el daemon informan el inicio de sesión rechazado por un servidor FTP o SFTP con el código de error
  `auth_failed` (HTTP y WebDAV siguen con `http_401`).
- **App de escritorio, cuando termine la cola:** con el daemon, la barra lateral muestra qué pasa cuando termine la
  cola, y **Change** elige nada, apagar, suspender o un comando, una vez o siempre. Un apagado o una suspensión en
  cuenta atrás aparece encima de todas las pestañas con **Cancel**, y la app pide al sistema que llame la atención
  sobre su ventana.
- `DownloadCommand::SetWhenDone` y `DownloadCommand::CancelWhenDone`, respondidos con el nuevo
  `WorkerToGuiMessage::WhenDone` (enviado solo con un daemon que tiene la opción).
- **Cuando termine la cola:** `kget queue when-done shutdown|sleep|command "<cmd>"|off` indica al daemon qué hacer
  cuando no quede ninguna descarga en cola, programada, en marcha o en pausa. Apagar y suspender esperan una cuenta
  atrás de 60 segundos que `kget queue when-done cancel` detiene; el comando se ejecuta sin shell y se detiene a los
  10 minutos. Por defecto vale una vez (`--always` lo mantiene), sobrevive a un reinicio del daemon y aparece en
  `kget queue list`, en la TUI y en `kget --doctor`. Cuando el sistema lo rechaza (sin permiso), el motivo va al
  `daemon.log`.
- El protocolo del daemon tiene `when_done.get`, `when_done.set` y `when_done.cancel`, y `JobSource` tiene
  `when_done`, `set_when_done` y `cancel_when_done` para la app de escritorio. El servidor MCP y la extensión del
  navegador no los ofrecen.
- **App de escritorio, aviso de versión nueva:** cuando sale un KGet más nuevo, la barra de estado dice "KGet X is
  available" y abre la página del release en el navegador; **×** oculta el aviso hasta el próximo inicio. La app
  pregunta como máximo una vez al día, en su propio hilo, y **Updates** en Settings desactiva la consulta
  (`gui.check_updates`, activado por defecto).
- **Aviso de versión nueva:** `kget --check-update` indica si hay una versión nueva de KGet, con el enlace a la
  release; con `--jsonl` imprime un evento `update` (`current`, `latest`, `newer`, `url`). Consulta GitHub a través
  del proxy configurado y se rinde a los 3 segundos; sin red, termina al momento con un mensaje claro y código de
  salida 1. `kget --doctor` muestra la misma línea. La línea de comandos nunca consulta por su cuenta.
- Para la app de escritorio, `kget::update::check_daily` consulta como máximo una vez al día (el último intento se
  guarda en `update-check.json` en el directorio de configuración); `gui.check_updates` en `config.json` lo desactiva.
- **App de escritorio, comando de una regla:** el formulario de Rules & Tags tiene **Run** (el programa y sus
  argumentos en una línea, con `{path}`, `{name}`, `{url}` y `{size}`, y una vista previa de la lista que entendió) y
  **Run time limit**, comprobados como en `kget --rules add`. La tarjeta de la descarga dice cuándo se ejecutó el
  comando de una regla o, en color de aviso, por qué falló.
- `WorkerToGuiMessage::RuleCommand` lleva el evento `rule_command` a los frontends.
- **Una regla puede ejecutar un comando después de la descarga:** la acción `run` de una regla inteligente (`"run":
  ["programa", "arg", ...]` en `config.json`, o `kget --rules add ... 'run=programa {path}'`) ejecuta un comando
  cuando el archivo se guarda, reemplazando `{path}`, `{name}`, `{url}` (sin credenciales) y `{size}` en sus
  argumentos. Se ejecuta sin shell, sin stdin y con un tiempo límite (`run_timeout`, 600 segundos por defecto), desde
  la línea de comandos, el daemon y la app de escritorio. Un código de salida distinto de cero es un aviso, nunca una
  descarga fallida; el resultado es un evento `rule_command` en `--jsonl` y una línea en el registro del daemon. Solo
  `config.json` define el comando: el servidor MCP, la extensión del navegador y el socket del daemon no pueden.
  `kget --rules list` y `--doctor` lo muestran.
- **Guía de la app de escritorio:** `docs/DESKTOP.md` (también en portugués y español) explica cómo instalar y usar
  la app de Linux y Windows: agregar descargas, programación y ancho de banda, la bandeja, el historial, torrents,
  reglas, Settings, el inicio de sesión en servidores, las descargas sin terminar después de reiniciar, el daemon y
  los enlaces `kget://`. El README apunta a ella.
- **`kget --doctor --jsonl`:** el diagnóstico en una línea JSON (`"event":"doctor"`), para scripts y herramientas
  de soporte. Las dos formas muestran el comando de una regla como programa y número de argumentos, y el proxy sin
  la contraseña.

### Cambiado
- La CLI `kget-<versión>-linux-x64` ahora se compila en Ubuntu 22.04 (glibc 2.35), como la app de escritorio, así que
  también funciona en Ubuntu 22.04 y Debian 12.
- La base de datos de la cola del daemon (`jobs.db`) pasa a la versión 3 del esquema, con la columna `scheduled_at` y
  la tabla `settings`. La actualización ocurre sola en el primer arranque y conserva los trabajos de la cola.
- Los comandos que hablan con el daemon (`kget queue ...`, la TUI, MCP y la app de escritorio) fallan a los 10
  segundos cuando el daemon no responde (detenido o congelado), en lugar de esperar para siempre. La app de escritorio
  pasa entonces a ejecutar ella misma las descargas nuevas.
- **Los comandos que KGet ejecuta nunca lo sobreviven:** el comando `run` de una regla y el comando de la acción al
  terminar la cola se detienen, con todo lo que iniciaron, al llegar a su tiempo límite, cuando se cancela la
  descarga (el primer Ctrl+C) y cuando KGet sale (un segundo Ctrl+C, el daemon se detiene o se cierra la app; un
  grupo de procesos en Linux y macOS, un Job Object en Windows). Un visor que el comando deja abierto al terminar
  sigue abierto y no retiene nada: la salida va a archivos temporales, así que el daemon no guarda un hilo por cada
  visor abierto.
- **App de macOS, enlaces de otras apps:** un enlace `kget://`, un enlace `magnet:` o WebDAV, o un archivo `.torrent`
  abierto con KGet ahora rellena la ventana New Download y trae la app al frente; la descarga empieza cuando haces clic
  en Download, como en la app de Linux y Windows. La app también pasa el enlace a `kget-bin` después de todas sus
  opciones, y rechaza un enlace que empiece por `-`.
- **Comandos de las reglas:** `kget --rules add` avisa cuando no se encuentra el programa del comando (por lo general
  una ruta con espacios sin comillas), y `rules add`, `--rules list` y `--doctor` dicen que el comando de una regla
  solo se ejecuta con `--organize` mientras la organización está desactivada.
- **Registro del daemon:** `daemon.log` registra cuando cada trabajo termina, falla (con el error; las URL pierden
  credenciales, query y fragmento) o se cancela.
- **Salida de texto del modo turbo (`-a`):** muestra solo la barra de progreso y una línea final, como la descarga
  simple. Las líneas `PROGRESS:` y los detalles de inicio (tamaño del archivo, soporte de rangos, número de partes)
  ya no salen en stdout. Los scripts que leían `PROGRESS:` deben usar `--jsonl`, cuyos eventos `progress` y `status`
  no cambiaron.

### Corregido
- **Un segundo Ctrl+C ya no corta un guardado.** Cuando sale de inmediato (la app de Mac pausa con una señal y
  cancela con una segunda), KGet primero deja terminar un guardado del estado de reanudación o de la configuración en
  curso, como máximo 2 s, así que no queda ningún archivo temporal. El estado de reanudación `.kget` ya se reemplazaba
  de forma atómica; en el modo turbo (`-a`) los datos descargados y luego el estado ahora se escriben en el disco antes
  del cambio, así que tras una caída o un corte de luz el estado nunca cuenta bytes que el archivo `.part` perdió.
- Windows: `kget-gui.exe` lleva el icono de KGet incorporado, así que el Explorador, la barra de tareas y los accesos
  directos ya no muestran el icono genérico de programa. Los tamaños del icono por debajo de 256 px ahora son BMP,
  como recomienda Windows.
- **Pausar y cancelar detienen las descargas FTP y SFTP a mitad del archivo.** Antes, solo tenían efecto cuando el
  archivo terminaba. Ahora la transferencia se detiene en menos de un segundo (también cuando un servidor FTP deja de
  enviar, o en un enlace SFTP lento), el archivo `.part` se conserva y reanudar continúa desde donde se detuvo. Ctrl+C
  en la CLI ahora cancela una descarga FTP o SFTP de forma limpia, en lugar de salir de inmediato.
- La app de escritorio ya no se cierra cuando el error de una descarga, su enlace o un enlace copiado es largo y tiene
  caracteres fuera del ASCII (por ejemplo un nombre de archivo con tildes) donde el texto se acorta.
- `kget --via-daemon` sin `--at`: el primer Ctrl+C decía "Stopping... partial data is kept", pero no hacía nada, y
  solo un segundo Ctrl+C salía. Ahora deja de seguirla al instante (salida 130), la descarga sigue en marcha en el
  daemon, y el mensaje lo dice y muestra `kget queue list` y `kget queue cancel <id>`.
- App de escritorio: cerrar la ventana (cuando ninguna bandeja mantiene KGet abierto) o elegir Quit KGet en la bandeja
  ahora pregunta antes si hay descargas locales en curso, en vez de detenerlas de inmediato. Con el daemon no se
  pregunta nada, porque sus descargas continúan.
- App de escritorio: un enlace enviado a la app abierta (una segunda apertura, un enlace `kget://`) ahora muestra la
  pestaña Downloads con el enlace en su campo de URL; desde History, Rules o Settings quedaba oculto.
- App de escritorio: con el daemon, la pestaña Settings ya no pide reiniciarlo: guardar ya hace que vuelva a leer
  `config.json`. La pregunta al salir ahora dice que las descargas sin terminar vuelven a la lista en el próximo
  inicio.
- **FTP y SFTP comprueban `--sha256`:** el SHA-256 esperado se aceptaba sin comprobar en las descargas FTP y SFTP (y
  en videos y modelos de Ollama): la descarga aparecía como verificada con el valor escrito, que iba al historial, y
  `--dedupe` podía reemplazar el archivo nuevo por un enlace duro a otro distinto que tenía ese hash. Ahora el hash
  del archivo se calcula y se compara, una diferencia falla y borra el archivo como en HTTP, y el historial solo
  guarda hashes calculados. Afecta a la línea de comandos, la app de escritorio, el daemon y el servidor MCP.
- Una diferencia de checksum se informa con un evento `verified` (`"ok": false`) en `--jsonl`, no dos.
- Con `--no-clobber`, un archivo que ya existe se queda como está: no se comprueba con `--sha256` (ni se borra), y
  ni los eventos ni el historial dicen que tiene un checksum comprobado.
- **App de macOS, menú Compartir:** la Share Extension nunca estaba en la app. Su build fallaba (una extensión empieza
  en `NSExtensionMain`, no en `main`) y el error quedaba oculto, así que "Compartir > KGet" faltaba desde que se creó.
  Ahora se compila, se firma con el App Sandbox (macOS ignora una extensión sin él) y la app se firma alrededor de
  ella, y un fallo detiene el build.
- **Pista para reanudar:** después de Ctrl+C, una descarga HTTP simple, WebDAV, FTP o SFTP que empezaría de nuevo
  indica ejecutar el mismo comando con `-c`, en lugar de prometer que el mismo comando la reanuda.
- **Salida cerrada:** `kget --doctor`, `--history` y `--rules list` terminan sin error cuando su salida se cierra
  antes de tiempo (`| head`), en lugar de fallar con un pánico.
- **Checksums:** una verificación SHA-256 fallida ya no informa "Integrity check finished" antes del error.
- **`kget queue list`:** la columna ID queda alineada con su encabezado.
- `kget mcp` sin `--root` ahora deja que el agente guarde donde el daemon en ejecución guarda las descargas, también
  cuando el daemon se inició con `kget daemon --download-dir`; antes, la carpeta venía de `config.json` (a menudo
  `~/Downloads`).
- `kget tui`: un trabajo que espera su hora de inicio ya no cuenta como activo, y con el daemon `q` sale enseguida
  (sus trabajos siguen) en vez de decir que se pausarán.
- El historial guarda un archivo `.torrent` o `.meta4` local con la ruta absoluta, para que reintentar funcione desde
  otra carpeta.
- `-a` con un enlace WebDAV ahora avisa que el turbo no se usa en WebDAV, en vez de ignorarlo.
- App de macOS: un enlace `kget://` abierto con KGet ya abierto ahora va a la ventana abierta, en vez de abrir una
  segunda.
- App de macOS: Compartir > KGet en Safari abre KGet con el enlace en la pantalla New Download. Antes, la extensión
  leía solo una de las formas en que puede llegar un enlace compartido, y se cerraba sin abrir nada.

### Desarrollo
- El CI y el workflow de la release descargan sus contenedores (Ubuntu 22.04, y Arch Linux para la comprobación del
  AUR) de `public.ecr.aws/docker/library/`, el espejo de AWS de las imágenes oficiales de Docker (mismos digests), en
  lugar de Docker Hub, cuyo límite de descargas anónimas por IP hacía fallar los trabajos de la app de escritorio y
  de los paquetes de Linux en los runners compartidos.
- El CI genera un DMG de prueba de la app de macOS en cada pull request que cambia `macos-app/`, `src/` o el build de
  la app, y lo guarda 7 días como el artefacto `macos-dmg-test` del run: descárgalo en la página Summary del run y
  prueba el cambio sin compilar en el Mac. No se publica nada ni se crea ninguna tag. Los pasos del build son los
  mismos del DMG de la release (`.github/actions/macos-dmg`).
- El CI compila `kget-gui` en Linux y Windows y comprueba que informa su versión.
- El CI genera el instalador de Windows, lo instala en modo silencioso, comprueba los archivos, el acceso directo del
  menú Inicio, el PATH y el registro de `kget://`, luego lo desinstala y comprueba que todo se eliminó. La release
  hace la misma comprobación.
- El CI genera el `.deb` y el AppImage, instala el `.deb` en un Ubuntu 22.04 limpio (archivos, `desktop-file-validate`,
  el manejador de `kget://`, el `--version` de los dos programas, desinstalación) y ejecuta el AppImage extraído. La
  release hace la misma comprobación antes de publicar.
- El CI ejecuta las pruebas unitarias de la app de escritorio en Linux y Windows.
- El CI abre la aplicación de escritorio: en Linux bajo Xvfb en el contenedor Ubuntu 22.04, en Windows con el OpenGL
  por software de Mesa. Comprueba que aparece la ventana "KGet Downloader", que la aplicación sigue en marcha 5
  segundos después y que una segunda ejecución pasa a ella, y luego la cierra. Antes ejecuta `--version` y `--doctor`.
- El workflow de la release puede firmar la app de macOS con un certificado Developer ID (hardened runtime,
  timestamp seguro) y notarizar y grapar (staple) la app y el DMG, con una clave de la API de App Store Connect.
  Solo se ejecuta cuando existen los cinco secretos `APPLE_*` del repositorio y se omite sin error cuando no existe
  ninguno; packaging/README.md los enumera y explica cómo obtener cada uno. Todavía no hay ninguno definido, así que
  el DMG no cambia.
- Nuevo módulo `kget::source`: el trait `JobSource` con `LocalSource` (un `JobManager` en este proceso) y
  `DaemonSource` (la cola del daemon), movido desde la interfaz de terminal para que la app de escritorio y futuros
  frontends lo compartan. Añade `submit_at`, `get`, `bandwidth`, `set_metered`, `download_dir`, `is_daemon`,
  `is_connected` y `connect_or_local`.
- **Cambio incompatible para quien usa `kget::app` como biblioteca:** `DownloadCommand` y `WorkerToGuiMessage` pasan
  a ser `#[non_exhaustive]`, así que un `match` necesita un brazo `_` (lo que se añada después ya no lo romperá).
  `DownloadCommand::Start` tiene el campo `scheduled_at`. Comandos nuevos: `Resume`, `Remove`, `SetMetered`. Mensajes
  nuevos: `Queued`, `Started`, `Attached`, `Removed`, `Forgotten`, `Backend`, `Bandwidth`, `Notice`.
  `WorkerToGuiMessage::job_id()` devuelve `None` para los mensajes sobre la app; `id()` devuelve 0 para ellos. Un
  trabajo terminado sigue en la cola hasta que el frontend envía `Remove`.
- `DaemonClient` abandona una petición a los 10 segundos (`with_timeout` lo cambia; `wait` suma su propio plazo) con
  el nuevo código de error del cliente `codes::TIMEOUT`. El flujo de eventos no tiene plazo.
- `kget::app`: `DownloadCommand::Start` tiene el campo `options`, `StartOptions` (etiquetas y opciones de torrent). Es
  `#[non_exhaustive]`: constrúyalo a partir de `StartOptions::default()`, así los ajustes que se añadan después van ahí
  sin romper el código que construye `Start`. `StartOptions::of(&job)` los lee de vuelta de un trabajo.
  `DownloadCommand::ConfigChanged` entrega un `config.json` modificado al worker, mediante el nuevo
  `JobSource::set_config`.
- **Fragmentos de changelog:** un pull request añade su entrada como `changelog.d/<card>.md`, en inglés, portugués y
  español, en lugar de editar los tres CHANGELOGs, así que las entradas de PRs paralelos ya no entran en conflicto.
  `scripts/changelog.py assemble X.Y.Z` las escribe en los CHANGELOGs al preparar la release, el CI comprueba su
  formato y `release.sh --dry-run` muestra el resultado y rechaza la release mientras haya fragmentos pendientes.
- El CI ejecuta `cargo clippy --all-targets --features gui -- -D warnings` en el job de la aplicación de escritorio en
  Linux, así que el código de la aplicación, incluidas la bandeja y D-Bus que solo existen en Linux, también pasa por
  clippy.
- Cada release adjunta `KGet-<versión>-package-manifests.tar.gz` con manifiestos listos para enviar a winget (el
  MSI), Scoop (los ejecutables de Windows) y AUR (`kget-bin`, a partir del .deb), rellenados con las URL y el SHA-256
  de la release por `scripts/package-manifests.py`. No se envía nada automáticamente; `packaging/README.md` describe
  cada paso. El CI comprueba los manifiestos con los esquemas de winget y Scoop, ejecuta `winget validate` y, en Arch
  Linux, compila, comprueba (`namcap`) e instala el paquete de AUR.
- `./release.sh --rehearse` ejecuta todo el workflow de release en la rama actual sin publicar: se ejecutan todas las
  compilaciones, los paquetes y las pruebas del instalador, y un job final comprueba los archivos que la release
  publicaría (nombres, `SHA256SUMS`, notas, manifiestos de los gestores de paquetes) con `scripts/release-files.sh`.
  No se ejecuta ningún paso de tag, release en GitHub, crates.io ni Homebrew; los archivos quedan como artefactos del
  workflow. Solo el job que crea la release tiene permiso de escritura.
- Las pruebas ya no abren nada con el sistema: una prueba de enlaces magnet abría el programa de torrent del sistema
  (KGet.app en un Mac) en cada `cargo test`. Toda llamada que abre un enlace, archivo o carpeta con el sistema pasa
  ahora por una sola comprobación. `KGET_OPEN_COMMAND` sustituye al abridor del sistema (`none`, `record:<archivo>` para
  escribir lo que se abriría, `fail` o `system`), y cuando `KGET_TEST` está definida, lo que hace `.cargo/config.toml`
  para todo lo que ejecuta cargo, kget se niega a abrir nada salvo que `KGET_OPEN_COMMAND` lo permita.
- `Config::set_values` escribe varias opciones en `config.json` de una vez, todas o ninguna, y conserva las claves
  que no conoce; `Config::gui_download_dir` da la carpeta en la que empieza la app de escritorio.
- `kget::app`: `StartOptions::login` (un `Login` con usuario y contraseña) y el mensaje
  `WorkerToGuiMessage::LoginRequired`, enviado antes del `Error` de una descarga cuyo servidor rechazó el inicio de
  sesión.

### Notas de actualización
- Quien usa la biblioteca: `KgetError` tiene una variante nueva, `AuthFailed`. `KgetError` no es
  `#[non_exhaustive]`, así que un `match` sobre él sin brazo `_` deja de compilar; agregue un brazo para
  `AuthFailed` (o un brazo `_`).

## [1.8.2] - 2026-12-15

### Corregido
- En Windows, abrir un archivo, carpeta o enlace (el comando `open` del REPL, la app de escritorio, enlaces magnet sin
  backend de torrent, la página web de Transmission) ahora usa directamente la API del shell de Windows en lugar de
  `cmd.exe`, así que los nombres de archivo con caracteres como `&`, `^` o `%` se abren correctamente.

## [1.8.1] - 2026-12-14

Versión de mantenimiento: dependencias actualizadas y un nuevo proceso de publicación. Las funciones y el
comportamiento de las descargas son los mismos que en 1.8.0.

### Cambiado
- **Las versiones se compilan y publican solo con GitHub Actions:** los binarios, el DMG de macOS, el paquete de
  crates.io y la fórmula de Homebrew salen de la misma ejecución del workflow.
- **Homebrew:** la fórmula ahora está solo en el tap. Instala con `brew install davimf721/kget/kget`.

### Seguridad
- Actualizadas cuatro dependencias que tenían avisos de seguridad publicados (RustSec): `libsqlite3-sys` (a través de
  `rusqlite`), `libz-sys`, `serde_json` y `url`. No determinamos si KGet estaba afectado por ellos.

### Desarrollo
- Las compilaciones de desarrollo ocupan menos disco: en una medición en un Mac Apple Silicon, `target/` después de
  `cargo build` pasó de 1,5 GB a menos de 1 GB. Los backtraces siguen mostrando archivo y línea del código de KGet.
  Para inspeccionar variables en un depurador, define `CARGO_PROFILE_DEV_DEBUG=full`.
- `scripts/clean-space.sh` muestra cuánto disco ocupan las compilaciones y ofrece borrarlas. No borra nada sin
  confirmación.
- Por defecto, `release.sh` no compila nada: comprueba que `main` está lista e inicia el workflow de publicación.
  `--local-build` genera los archivos de macOS sin publicarlos. Enviar una tag ya no inicia una publicación, y se
  eliminó `build-cross.sh`.
- El CI comprueba el paquete de crates.io con `cargo publish --dry-run`.
- Documentación actualizada para 1.8, incluidos los ejemplos de la biblioteca en portugués y español que ya no
  compilaban.

### Notas de actualización
- **Biblioteca (posible ruptura):** `rusqlite` pasó de 0.40 a 0.41. Si tu proyecto usa la crate `Kget` junto con otra
  versión de `rusqlite`, Cargo puede rechazar la compilación, porque solo se puede enlazar una versión de
  `libsqlite3-sys`. Pasa tu proyecto a `rusqlite` 0.41.
- **Biblioteca:** tu proyecto tiene su propio `Cargo.lock`, así que ejecuta `cargo update` para recibir también las
  versiones nuevas de `libz-sys`, `serde_json` y `url`.

## [1.8.0] - 2026-10-23

### Añadido
- **Descarga de modelos de IA (`hf://`, `ollama://`):** `kget hf://org/repo[@rev][/ruta]` descarga un modelo,
  dataset (`hf://datasets/…`) o space (`hf://spaces/…`) de Hugging Face, y las URLs `huggingface.co/…/resolve|blob|tree/…`
  también funcionan. Filtra archivos con globs en `--include`/`--exclude`, elige rama, tag o commit con `--revision`
  y usa `--hf-cache` para escribir en la caché estándar del hub, de modo que `transformers` reutilice los archivos.
  Los archivos LFS se verifican con su SHA-256. El token se lee de `HF_TOKEN`, `HUGGING_FACE_HUB_TOKEN`, el archivo
  de token de `hf auth login` o el llavero (`hf://token@huggingface.co`).
  `kget ollama://llama3.2:3b` descarga un modelo al directorio de modelos de Ollama (`OLLAMA_MODELS`), para que
  `ollama run` lo encuentre, y verifica el digest de cada blob. Con `-O <dir>` guarda archivos normales. Ambos
  descargan `-j` archivos a la vez con el motor turbo, y una descarga interrumpida omite los archivos ya completos.
- **Daemon y cola en segundo plano:** `kget daemon` (`--foreground`, `status`, `stop`) ejecuta un servicio local de
  descargas con cola persistente (`jobs.db`): los trabajos sin terminar continúan tras reiniciar. Gestiónalo con
  `kget queue add|list|status|cancel|pause|resume|rm|watch`, o envía una sola descarga con `kget <url> --via-daemon`.
  Los clientes hablan JSON-RPC 2.0 delimitado por líneas sobre un socket Unix (TCP de loopback con token en Windows).
  Se configura en la nueva sección `daemon` de `config.json`.
- **Servidor MCP para agentes de IA (`kget mcp`):** Claude Code y otros clientes MCP pueden descargar, consultar el
  progreso, pausar, reanudar, cancelar, buscar en el historial, verificar checksums y leer la configuración
  (9 herramientas). Regístralo con `claude mcp add kget -- kget mcp`. Las escrituras quedan limitadas a `--root`
  (por defecto, el directorio de descargas del daemon). Usa el daemon si hay uno en marcha (`--no-daemon`,
  `--start-daemon`).
- **Interfaz de terminal (`kget tui`):** vistas de cola, detalle e historial a pantalla completa. Añade URLs,
  pausa/reanuda, cancela, reintenta, elimina, abre archivos y busca o filtra el historial con el teclado. Usa el
  daemon si hay uno en marcha (`--daemon` inicia uno, `--local` ejecuta las descargas en el propio proceso).
- **Extensión de navegador (`browser-extension/`):** extensión Manifest V3 para Chrome, Chromium, Edge, Brave y
  Firefox. Añade el menú contextual "Download with KGet", un popup con progreso en vivo, interceptación opcional de
  las descargas del navegador y envío opcional de cookies. `kget native-host install|uninstall [--browser …]
  [--extension-id …]` registra el puente de native messaging con el daemon.
- **Reglas inteligentes, etiquetas y duplicados:** las reglas de `config.json` ordenan descargas en carpetas
  (`{category}`, `{domain}`, `{ext}`, `{protocol}`, `{date:%Y-%m}`), añaden etiquetas y fijan conexiones, límite de
  velocidad, extracción o checksum obligatorio. Las reglas pueden coincidir por dominio, regex, glob, extensión,
  categoría, tipo MIME, tamaño o protocolo, y gana la primera que coincida. Hay carpetas por categoría integradas y
  opcionales. Gestiona las reglas con `--rules list|test|add|remove|enable|disable` y aplícalas con
  `--organize`/`--no-organize`. `--rules suggest` propone reglas a partir del historial; con `--ai`, consulta a
  Claude y envía solo recuentos agregados, tras tu confirmación.
  `--tag` guarda etiquetas en el historial. `--duplicates skip|ask|download|link` decide qué pasa cuando una URL ya
  se descargó. `--dedupe` sustituye el contenido idéntico por un enlace duro.
- **Contraseñas guardadas en el llavero del sistema:** Llavero de macOS, Administrador de credenciales de Windows o
  Secret Service en Linux/BSD (feature `keychain`, activa por defecto, Rust puro). Las contraseñas de FTP, SFTP
  (contraseña y frase de la clave), WebDAV y proxy se buscan cuando la URL tiene usuario pero no contraseña. KGet
  pregunta en el terminal y ofrece guardar la contraseña. `--save-credentials` la guarda sin preguntar. Gestiona las
  contraseñas con `--credentials list|status|add|delete` (también el comando `credentials` del REPL).
  `KGET_KEYCHAIN=off` lo desactiva.
- **Búsqueda en el historial:** `--history` filtra por `--status`, `--domain`, `--type`, `--protocol`,
  `--since`/`--until` (`7d`, `12h`, `today`, fechas), `--search` y `--tag`. Ordena con
  `--sort newest|oldest|largest|smallest|name|fastest`, pagina con `--history-limit`/`--history-offset` e imprime
  JSON con `--json` (JSON Lines con `--jsonl`). El comando `history` del REPL acepta los mismos filtros. Las entradas
  ahora registran protocolo, duración, velocidad media, resultado del checksum y etiquetas.
- **Selección de archivos y seeding de torrents:** `--list-files` muestra el contenido numerado de un enlace magnet
  o archivo `.torrent`. `--select 1,3-5` y `--select-glob "*.mkv"` descargan solo una parte. `--seed-ratio 1.5` y
  `--seed-time 2h` siguen compartiendo después (valores por defecto: `torrent.seed_ratio` / `torrent.seed_time_secs`).
  Las estadísticas del swarm (peers, seeders, velocidades, ratio, trackers) llegan como eventos `torrent_stats` y se
  muestran en la TUI, la GUI egui y la app de macOS. La selección, el listado de archivos y el tiempo de seeding
  requieren el cliente nativo (`torrent-native`); Transmission admite la selección y el ratio de seeding.
- **HTTP/2, HTTP/3 y mirrors en paralelo:** `--http-version auto|1.1|2|3` (o `optimization.http_version`) para las
  descargas turbo. `auto` negocia HTTP/2 mediante ALPN. HTTP/3 es experimental y requiere compilar con la feature
  `http3` y `RUSTFLAGS="--cfg reqwest_unstable"`. Las descargas Metalink piden fragmentos a todos los mirrors a la
  vez y descartan los que fallan.
- **Eventos JSONL** (sigue siendo `"v":1`): `phase` (`verifying` con `algorithm`, o `extracting`), `rule`,
  `duplicate` y `torrent_stats`. Las entradas de `files` incluyen `selected` cuando hay una selección.
- **Biblioteca:** `jobs::JobManager` (cola con concurrencia limitada, pausar/reanudar, `JobEvent`s por suscriptor),
  `runner::{DownloadJob, RunContext, Reporter, run_job}`, `queue::{HistoryQuery, HistoryStore, HistorySort}`,
  `credentials`, `hf`, `ollama`, `fetch`, `rules`, `dedupe`, `daemon::client::DaemonClient`, `http::HttpVersion`,
  `AdvancedDownloader::{set_mirrors, set_http_version}`, los métodos del builder `.include()`, `.exclude()`,
  `.revision()`, `.hf_cache()` y `.parallel_files()`, y `config::set_config_dir_override`. `JsonEvent`/`JobEvent`
  también implementan `Deserialize`.
- **App de macOS:** lee el historial con `kget --history --json`, muestra el estado "extrayendo" y el algoritmo del
  checksum a partir de los eventos `phase`, y muestra un resumen del swarm del torrent.
- **El modo interactivo (`kget -i`) ahora cubre la CLI:** todas las flags de descarga (`--checksum`, `--checksum-url`,
  `--extract`, `-c`, `--no-clobber`, `-H`, `--retries`, `--timeout`, `--at`, `-j`, protocolos forzados) y
  `-l`/`-p` por descarga, sin guardarse. Nuevos comandos: `batch`, `info`, `retry`, `open`, `reveal`,
  `checksum`, `verify`, `extract`, `doctor`, `cd`/`pwd`, `set` (valores de la sesión), `history N|failed|completed|search|clear`,
  `config path|reset`, `version`, `help <tema>`. Autocompletado con Tab, historial guardado entre sesiones,
  varias URLs por línea, y Ctrl+C detiene la descarga en curso (conservando el `.part`) en lugar de ignorarse.

### Cambiado
- **Nuevo motor turbo:** las peticiones de rango ahora se ejecutan como tareas tokio con reqwest asíncrono, en lugar
  de un pool rayon de clientes bloqueantes. Una conexión ociosa divide el rango que terminaría último (work stealing,
  hasta 512 KiB), y HTTP/2 multiplexa los rangos sobre pocas conexiones. El formato de reanudación `.kget` no cambia.
- **El historial se guarda en SQLite** (`history.db`, WAL, seguro con varios procesos) en lugar de `history.json`, y
  conserva las últimas 10.000 entradas. `--history` ganó la columna Size.
- Un único camino de descarga (`kget::runner`) para la CLI, el modo batch, el REPL, la GUI egui, el daemon y MCP.
  Las credenciales guardadas, los eventos de fase y los detalles del historial (duración, velocidad) funcionan igual
  en todos.
- `--save-config` guarda la contraseña del proxy en el llavero del sistema. Sigue sin escribirse nunca en `config.json`.
- En un terminal, KGet pregunta antes de volver a descargar una URL cuyo archivo anterior sigue existiendo (elige con
  `--duplicates`). Las ejecuciones no interactivas vuelven a descargar, como antes.
- SIGTERM y SIGHUP detienen limpiamente las descargas de la CLI, como Ctrl+C: los datos parciales se conservan para
  reanudar.
- `tokio` es ahora una dependencia central. La feature `async` solo controla los helpers asíncronos del builder.
- Las features por defecto son ahora `keychain` y `tui`.

### Corregido
- Reanudar una descarga simple después de que cambiara el archivo remoto podía mezclar bytes antiguos y nuevos.
  KGet ahora guarda los validadores en `<archivo>.kget`, envía `If-Range` y reinicia cuando el archivo cambió.
- Una descarga simple que reanuda un `.part` del modo turbo ahora solo confía en el prefijo completo.
- Los errores de escritura (disco lleno, cuota, archivo demasiado grande) se reintentaban con un offset
  desincronizado. Ahora la descarga falla de inmediato y conserva el archivo parcial para `-c`.
- Un estado `.kget` corrupto o inconsistente (fragmentos solapados o desordenados) se rechaza en lugar de usarse.
- Cuando un servidor responde al rango de un fragmento con `200` o `416`, KGet ahora prueba otro mirror o reinicia
  la descarga como flujo único en lugar de fallar.
- Reanudar (`-c`) en un servidor que ignora `Range` y reenvía el archivo completo hacía fallar los builds de debug
  y rompía el límite de velocidad en los builds de release.
- `sanitize_filename` podía dejar puntos o espacios al final tras truncar (`. . a`).
- El parser de archivos de checksum entraba en pánico con líneas como `) (` y aceptaba hashes no hexadecimales.
- Una descarga fallida o cancelada guardada con `-O archivo` queda registrada con ese nombre, para poder reanudarse.

### Seguridad
- La extracción de archivos ahora ocurre en un directorio temporal hermano y rechaza todos los enlaces simbólicos antes
  de publicar archivos, evitando que un archivo extraído redirija una descarga posterior fuera del directorio permitido.
- Las URL FTP rechazan CR/LF en credenciales y rutas decodificadas antes de llegar a la capa de comandos FTP.
- `ProxyConfig` nunca serializa la contraseña del proxy y la oculta en la salida de `Debug`. Las contraseñas nunca
  aparecen en `config.json`, el historial, los logs ni los eventos JSONL.
- Daemon: el socket Unix tiene modo `0600` en un directorio `0700`. El modo TCP solo acepta loopback, con un token de
  256 bits en un archivo accesible solo para el dueño. Las peticiones tienen un límite de 1 MiB, y se validan
  cabeceras y URLs. Las salidas quedan dentro del directorio de descargas (sin `..`, escapes por symlink ni nombres
  anidados) salvo que `daemon.allow_outside_download_dir` esté activo. Los secretos se ocultan en las respuestas y en
  `daemon.log`.
- MCP: toda escritura, y todo archivo leído por `verify_checksum`, queda limitado a `--root`.
- Host nativo: comprueba la extensión que llama contra `allowed_origins.json`, reenvía solo nombres de archivo y
  elimina `Cookie`/`Authorization`/`Proxy-Authorization` salvo que se activen las cookies. Solo acepta enlaces
  http(s), ftp(s) y magnet, y `open` rechaza ejecutables.
- Los tokens de Hugging Face nunca se registran y se descartan en redirecciones a otro host.

### Desarrollo
- Workspace de Cargo con `crates/kget-ffi`: bindings UniFFI 0.32 (Swift, Kotlin) sobre `JobManager` (`KgetEngine`,
  listener de eventos). `scripts/gen-bindings.sh`, `scripts/build-xcframework.sh` y `scripts/swift-smoke-test.sh`
  los generan y prueban. `default-members = ["."]` mantiene los comandos `cargo` simples en el paquete `Kget`.
- Nuevas suites de pruebas: `job_manager_tests`, `history_tests`, `robustness_tests`, `fuzz_regressions`,
  `model_tests`, `model_env_tests`, `smart_rules_tests`, `daemon_tests`, `mcp_tests`, `native_host_tests`,
  `bench_turbo` (benchmark ignorado por defecto), pruebas del engine de `kget-ffi` y la suite `node --test` de la
  extensión.
- `fuzz/`: crate cargo-fuzz con 12 objetivos sobre `kget::fuzz_api`. La CI ganó un job rápido de fuzzing y un job FFI
  en macOS (bindings y un smoke test en Swift).
- Variables para pruebas: `KGET_HF_ENDPOINT`, `KGET_OLLAMA_REGISTRY`, `KGET_KEYCHAIN=mock`, `KGET_RUNTIME_DIR`,
  `KGET_DAEMON_TRANSPORT=tcp`, `KGET_NATIVE_HOST_DIR`, `KGET_ANTHROPIC_BASE_URL`.

### Notas de actualización
- **Historial:** la primera ejecución importa `history.json` a `history.db` y conserva el archivo antiguo como
  `history.json.bak`. Una base de datos ilegible se mueve a `history.db.corrupt`. Los binarios `kget` antiguos siguen
  leyendo `history.json` y no ven las entradas nuevas. La app de macOS vuelve a `history.json` con un binario antiguo.
- **Configuración:** nuevos campos opcionales, todos con valor por defecto, así que los archivos existentes cargan
  sin cambios: `rules_enabled` (`false`), `builtin_rules` (`true`), `organize_dir`, `rules`,
  `daemon.{download_dir, allow_outside_download_dir, max_concurrent}`, `optimization.http_version` y
  `torrent.{seed_ratio, seed_time_secs}`.
- **Biblioteca (puede romper):** `http::ClientOptions` tiene el nuevo campo público `http_version`, así que añade
  `..Default::default()` a los literales. Los `match` exhaustivos necesitan nuevos brazos:
  `Protocol::{HuggingFace, Ollama}`, `JsonEvent::{Phase, Rule, Duplicate, TorrentStats}` y
  `WorkerToGuiMessage::TorrentStats`. `FileEntry` tiene el nuevo campo `selected`. `app::JobId` es ahora un
  re-export de `jobs::JobId` (sigue siendo `u64`).
- **Features:** `keychain` y `tui` vienen activas por defecto (`--no-default-features` compila sin ellas). `http3`
  es experimental y requiere `RUSTFLAGS="--cfg reqwest_unstable"`. `async` ahora solo activa `download_async()` /
  `download_all_async()`.
- **Consumidores de JSONL:** el protocolo sigue siendo `"v":1`. Ignora los tipos de evento y campos que no conozcas.

## [1.7.1] - 2026-10-18

### Corregido
- **El modo turbo podía generar archivos corruptos en silencio:** reanudar una descarga paralela interrumpida
  trataba el archivo preasignado como completo y los fragmentos cortados por el servidor se aceptaban como completos.
  Ahora las descargas usan `<archivo>.part` + un estado `<archivo>.kget` validado contra el servidor; cada fragmento
  debe estar completo y los reintentos continúan desde el byte exacto.
- **Las flags de la CLI se guardaban para siempre en `config.json`.** Ahora solo valen para la ejecución actual;
  usa `--save-config` para guardarlas (la contraseña del proxy nunca se guarda).
- **El proxy HTTP no cubría descargas HTTPS y SOCKS5 no funcionaba;** los proxies inválidos se ignoraban.
- **La app de macOS no encontraba yt-dlp instalado con Homebrew** al abrirse desde el Dock/Finder, y marcaba los vídeos descargados como fallidos.
- yt-dlp podía bloquearse con muchos avisos; ahora se muestra su mensaje de error.
- `--sha256` se ignoraba en modo silencioso/biblioteca y cuando el servidor no admitía Range.
- La descarga simple ya no deja un archivo truncado con el nombre final; HTTP 429/5xx respetan `Retry-After`.
- Las respuestas brotli se descomprimían, alterando el archivo guardado.
- `cargo test`, el ejemplo de la biblioteca y 10 doctests no compilaban; los tests ya no modifican la configuración real.
- El historial podía borrarse o perder entradas; las credenciales de las URLs ya no se guardan.
- Un `config.json` antiguo o parcial ya no impide iniciar KGet.
- FTP/SFTP/WebDAV/Metalink/torrent se detectan por el esquema; FTP y SFTP tienen timeouts y reanudación.
- Se leen manifiestos Metalink 3.x y se verifican SHA-512/MD5.
- Modo batch con concurrencia limitada (`-j`) y nombres únicos.
- GUI egui: las descargas simultáneas ya no comparten progreso ni cancelación.
- macOS: la Share Extension ya no corta URLs con `&`; se acepta `webdav://`; se encuentra el `kget` de Homebrew en Apple Silicon.

### Añadido
- `-c/--continue`, `--no-clobber`, `--retries`, `--timeout`, `-j/--jobs`, `--save-config`, `--doctor`, `--checksum`, `--checksum-url`.
- `KGET_YTDLP_PATH` y campo "yt-dlp path" en la app de macOS; Pausar/Reanudar en la app.
- Protocolo JSONL versionado (`"v":1`) para todos los protocolos.
- Archivos `.torrent` (locales y URLs) con el cliente nativo.
- CI en GitHub Actions y workflow de release (binarios, crates.io, Homebrew).

### Eliminado / Obsoleto
- Código de caché/compresión sin uso (obsoleto); `--no-cache` oculto; dependencias sin uso eliminadas.

## [1.7.0] - 2026-05-24

### Añadido
- **Descarga en lote (`--batch urls.txt`):** descarga múltiples archivos en paralelo desde un archivo de texto plano — una URL por línea, las líneas que empiezan con `#` se ignoran. Todas las URLs se ejecutan concurrentemente via hilos del SO. Estado `[OK]`/`[FAIL]` por URL; resumen al final.
- **Pestaña de historial en la app macOS:** nuevo elemento "History" en la sidebar lee el `history.json` persistente generado por la CLI Rust. Muestra todas las descargas con fecha, tamaño y badge de estado. Pasa el cursor sobre una fila para revelar el botón de re-descarga.
- **Drag-and-drop de URLs en la ventana macOS:** arrastra cualquier enlace HTTP/HTTPS/FTP/magnet desde Safari, Chrome o cualquier app y suéltalo en la ventana de KGet. Un overlay azul translúcido aparece durante el hover; al soltar, la URL aterriza en la barra de entrada lista para iniciar.
- **Monitor de portapapeles en la app macOS:** la app vigila el portapapeles cada 1,5 s. Cuando se detecta una nueva URL HTTP, HTTPS, FTP, SFTP o magnet, aparece un banner descartable con un botón "Download" de un clic. El banner se suprime si la URL ya está en la lista actual.
- **Headers HTTP personalizados (`-H "Nombre: Valor"`):** pasa una o más flags `-H` para inyectar headers arbitrarios en descargas simples y turbo. Se pueden apilar múltiples headers. Funciona en los modos URL única, lote e interactivo.
- **Sparkline de velocidad en la app macOS:** cada fila de descarga activa muestra un gráfico de velocidad en tiempo real de 44×16pt que acumula las últimas 30 lecturas. Construido con SwiftUI `Path` + gradiente mediante el nuevo componente `SparklineView`.
- **Auto-extracción de archivos:** `kget --extract` ejecuta automáticamente `unzip`, `tar` o `7z` en el archivo descargado cuando la extensión es `.zip`, `.tar.gz`, `.tgz`, `.tar.bz2`, `.tar.xz` o `.7z`. Controlable mediante la nueva opción "Auto-extraer archivos" en Ajustes macOS → Descargas.
- **Programación de descarga (`--at "HH:MM"`):** pospone una descarga CLI a una hora local específica. El proceso duerme hasta que se alcanza el minuto objetivo, luego inicia la descarga.
- **Integración yt-dlp (`--ytdlp`, auto-detectado):** si `yt-dlp` (o `youtube-dl`) está instalado, las URLs de YouTube, Vimeo, Twitch, TikTok, Instagram, Bilibili y 10+ otras plataformas se enrutan automáticamente por él. Calidad seleccionable via `--quality best|1080p|720p|480p|360p|audio`.
- **Soporte WebDAV (`webdav://`, `webdavs://`):** nuevo adaptador `WebDavDownloader` en `src/webdav/mod.rs` convierte `webdav://` → `http://` y `webdavs://` → `https://`, extrae credenciales incrustadas e inyecta header `Authorization: Basic`. Detectado automáticamente por el scheme de la URL; flag explícita `--webdav` también disponible.
- **Share Extension (`Compartir > KGet`):** la Share Extension de macOS ya está completa. `ShareViewController` codifica la URL compartida como `kget://download?url=<encoded>` y abre la app principal. Compilada e incrustada en `KGet.app/Contents/PlugIns/KGetShareExtension.appex` por `build-native-macos.sh`.
- **Revisión de la API pública de la biblioteca (`src/builder.rs`, `src/error.rs`, `src/events.rs`, `src/checksum.rs`):**
  - **Patrón Builder** — `kget::builder(url)` y `kget::batch([...])` reemplazan los argumentos posicionales. Métodos fluidos: `.output()`, `.connections()`, `.speed_limit()`, `.proxy()`, `.sha256/sha512/sha1/md5/blake3()`, `.verify_from()`, `.header()`, `.retry()`, `.range()`, `.quiet()`.
  - **Errores tipados** — enum `KgetError` (`Network`, `Io`, `ChecksumMismatch`, `Protocol`, `Cancelled`, `NotFound`, `SidecarError`, `Other`) con impls `From` para `reqwest::Error`, `std::io::Error` y `Box<dyn Error>`.
  - **Canal de eventos** — `.spawn()` retorna `(JoinHandle, Receiver<DownloadEvent>)` con variantes `Progress { percent, speed_bps, eta_secs }`, `Status`, `Completed`, `Error`.
  - **Métricas de descarga** — struct `DownloadResult` con `path`, `bytes_downloaded`, `avg_speed_bps`, `duration`, `connections_used`, `checksums`.
  - **Descarga en memoria** — `.download_to_bytes() -> Vec<u8>` y `.download_to_reader() -> impl Read`.
  - **Checksums multi-algoritmo** — SHA-256, SHA-512, SHA-1 (crate `sha1`), MD5 (crate `md-5`), BLAKE3 (crate `blake3`). Enum `ChecksumAlgorithm` + `compute_checksum()` en `src/checksum.rs`.
  - **Reintento configurable** — `RetryConfig { max_attempts, backoff: Backoff::Exponential { base_ms, max_ms }, retry_on_status }`.
  - **Lote con control de concurrencia** — `BatchBuilder::concurrency(n)` usa pool de hilos Rayon; retorna `Vec<BatchResult>`.
  - **API Async** — `DownloadBuilder::download_async()` y `BatchBuilder::download_all_async()` con `--features async`. Ambos usan `tokio::task::spawn_blocking`.

### Corregido
- **`AdvancedDownloader::new()` entraba en pánico si fallaba el build del cliente HTTP** — tipo de retorno cambiado de `Self` a `Result<Self, …>` para que el error se propague en lugar de crashear.
- **El throttle paralelo era por hilo** — con N conexiones y límite de 1 MB/s, el throughput real era N×1 MB/s. Reemplazado por `Arc<Mutex<TokenBucket>>` global compartido entre todos los workers rayon; la tasa agregada ahora está correctamente limitada.
- **`file.set_len(total_size)` ocurría antes de confirmar soporte de ranges** — si el servidor devolvía 200 en lugar de 206, el archivo era preasignado y luego sobreescrito por una descarga completa, produciendo resultado corrupto. La preasignación ahora solo ocurre cuando `supports_range` está confirmado.
- **El prompt de integridad ISO leía de stdin en contexto de biblioteca/automatización** — `AdvancedDownloader` ahora tiene campo `ResumePolicy` (`Ask` / `AlwaysResume` / `AlwaysRestart`). Los llamadores de la biblioteca establecen `AlwaysResume` para evitar bloqueos.
- **Tipo MIME ISO incorrecto** — `"application/x-iso9001"` (norma ISO 9001) corregido a `"application/x-iso9660-image"`.
- **`verify_file_sha256` imprimía en stdout incondicionalmente** — todas las llamadas `println!` eliminadas; los mensajes ahora se envían solo via callback opcional.
- **El descargador simple reintentaba en 404/403/410** — los errores 4xx permanentes ahora fallan inmediatamente; solo las respuestas 5xx transitorias y los errores de conexión se reintentan.
- **`validate_filename` era insuficiente** — ahora también rechaza: bytes nulos (`\0`), secuencias de path traversal (`..`), nombres de archivo de más de 255 bytes y nombres de dispositivos reservados de Windows (CON, PRN, AUX, NUL, COM1–COM9, LPT1–LPT9) — case-insensitive, con o sin extensión.
- **`sftp/mod.rs`: `CheckResult::Failure` continuaba silenciosamente** — el caso de error interno de libssh2 ahora devuelve un error grave y aborta la conexión en lugar de eludir la verificación de host-key.

### Cambiado
- **App macOS SwiftUI — rediseño completo:** layout `NavigationSplitView` con sidebar colapsable para navegación por filtros (Todos / Activos / Completados / Con Fallo con badges de recuento en tiempo real); barra de entrada URL limpia con toggle Turbo inline; barra de progreso fina de 3px con animación shimmer reemplazando la barra multi-segmento anterior; filas de descarga con status dot, type badges (Turbo / ISO / Torrent) e iconos de acción compactos.
- **GUI egui (Linux/Windows) — rediseño completo:** paleta de colores inspirada en Apple iOS adaptativa al sistema; sidebar izquierda (180px) con navegación Library y badges de recuento por categoría; botón de toggle oscuro/claro; barra de progreso fina de 3px con shimmer; tarjetas de descarga con status dot, type badges, botones de acción limpios; sombras en las tarjetas; barra de estado con estadísticas en tiempo real.
- **El tema egui ahora es adaptativo al sistema:** lee la preferencia de oscuro/claro del SO al inicio; botón de anulación manual en la sidebar.

## [1.6.3] - 2026-05-21

### Añadido
- **Soporte Metalink (`.meta4` / `.metalink`):** `kget --metalink archivo.meta4` analiza el manifiesto RFC 5854, prueba mirrors en orden de prioridad y verifica SHA-256 tras la descarga. Funciona en la CLI (`--metalink`) y en el modo interactivo (`download --metalink`). Auto-detectado por la extensión del archivo.
- **Historial persistente de descargas:** cada descarga en CLI y modo interactivo queda registrada en `history.json` en el directorio de configuración del SO. Consulte con `kget --history`; limpie con `kget --history-clear` (o `--history-clear completed`). El modo interactivo gana los comandos `history`, `history clear` e `history clear completed`.

## [1.6.3] - 2026-05-10

### Añadido
- **Eventos JSONL experimentales en la CLI:** `--jsonl` emite eventos `started`, `progress`, `status`, `completed` y `error` para agentes, scripts y futuros frontends.
- **Filtros en la GUI:** la app macOS y la GUI Rust ahora filtran descargas por todas, activas, completadas y fallidas/canceladas.
- **Más acciones de descarga:** macOS y la GUI Rust exponen Copiar URL, Abrir Archivo, Abrir Carpeta y Copiar SHA256 cuando hay checksum.
- **SHA256 esperado en la GUI Rust:** la GUI Linux/Windows puede enviar un hash SHA256 esperado al worker de descarga.

### Cambiado
- **Las preferencias de macOS ahora afectan el comportamiento real:** modo avanzado por defecto, notificaciones y límite de velocidad se guardan y se aplican a nuevas descargas.
- **Versión de macOS corregida:** los metadatos de la app/extensión usan 1.6.3 y las etiquetas visibles leen la versión del bundle en vez de strings hardcoded.
- **Los límites de velocidad ahora regulan descargas HTTP:** las descargas HTTP simples y avanzadas respetan el límite configurado en bytes/s.

### Corregido
- **Fallback de metadatos en descarga avanzada:** cuando `HEAD` falla o no devuelve `Content-Length`, KGet prueba `Range: bytes=0-0` antes de rendirse.
- **Progreso correcto al reanudar:** las descargas avanzadas inicializan el progreso con el tamaño parcial existente en vez de reiniciar visualmente desde cero.
- **El modo JSONL ya no mezcla líneas humanas de progreso avanzado en la salida de máquina.**

## [1.6.2] - 2026-04-28

### Corregido
- **Las descargas SFTP eran completamente no funcionales.** La implementación anterior pasaba la cadena completa `sftp://…` directamente a `TcpStream::connect` y la usaba como ruta remota, provocando un fallo inmediato en cada llamada SFTP. El módulo fue reescrito por completo:
  - La URL se parsea correctamente para extraer `host`, `puerto`, `usuario` y `ruta remota`.
  - Autenticación en orden de prioridad: contraseña en la URL → agente SSH activo → archivos de clave predeterminados (`~/.ssh/id_ed25519`, `~/.ssh/id_rsa`, `~/.ssh/id_ecdsa`).
  - Archivo transmitido en chunks de 32 KB con barra de progreso en tiempo real.
  - Mensajes de error claros y accionables en cada punto de fallo.
- **El login anónimo FTP fallaba cuando la URL no contenía usuario.** `url.username()` de la crate `url` devuelve una cadena vacía `""` (no `None`) cuando la URL no tiene segmento de usuario. Pasar `""` a `ftp.login()` hacía que los servidores FTP anónimos rechazaran la conexión. El downloader ahora usa `"anonymous"` como fallback.

### Añadido
- **Modo interactivo completamente implementado.** Anteriormente `kget --interactive` abría un REPL que solo imprimía `"Would download: …"` sin realizar ninguna descarga. El modo ahora está completo:
  - Banner de entrada con arte ASCII en fuente de bloques Unicode.
  - Editor de línea `rustyline` con historial de comandos persistente.
  - `download [flags] <url>` — activa el downloader correcto según los flags:
    - Por defecto: HTTP/HTTPS simple con retry y barra de progreso.
    - `-a` / `--advanced` / `--turbo`: `AdvancedDownloader` (paralelo con byte range, reanudable).
    - `--ftp`: downloader FTP con fallback anónimo.
    - `--sftp`: downloader SFTP con autenticación SSH multi-método.
    - `--torrent` o prefijo `magnet:?` detectado automáticamente: motor de torrent nativo.
    - Flags `-o <ruta>`, `-q` (silencioso), `--sha256 <hash>` soportados.
  - `config [show | set <clave> <valor>]`: lee y persiste configuraciones (`connections`, `speed-limit`, `compression`, `cache`).
  - Comandos `clear`, `version`, `help` / `?`; `get` y `dl` como alias de `download`.
  - Los errores se imprimen y el REPL continúa — un error de descarga nunca cierra la sesión.

### Cambiado
- **Manejo de errores en locks Mutex en `AdvancedDownloader`:** todas las llamadas `.unwrap()` en `Mutex::lock()` reemplazadas por `.expect("…")` con mensajes descriptivos.
- **Limpieza de la API pública de `Optimizer`:** eliminados atributos `#[allow(dead_code)]` de los métodos públicos `compress`, `get_cached_file` y `cache_file`.

## [1.6.1] - 2026-04-27

### Añadido
- La app macOS ahora valida enlaces magnet antes de crear la tarjeta de descarga.
- Las descargas completadas incluyen acciones Abrir Archivo y Abrir Carpeta.
- Menú contextual en las tarjetas de macOS: Copiar URL, Abrir Carpeta, Reiniciar y Eliminar.
- Atajos en la app macOS: `Cmd+V`, `Cmd+L`, `Esc` y `Delete`.
- Verificación SHA256 esperada por CLI `--sha256 <hash>` y por biblioteca con `DownloadOptions::expected_sha256`.
- Helper público `verify_file_sha256` para usuarios de la biblioteca.
- Notificaciones nativas de finalización y error en la GUI Rust para Linux y Windows mediante `notify-rust`.

### Cambiado
- URLs o magnets duplicados ahora enfocan la tarjeta existente en macOS en vez de crear otra.
- Las descargas avanzadas respetan el límite de conexiones del optimizador y rechazan respuestas inválidas de byte range.
- Documentación de biblioteca actualizada en inglés, portugués y español para la API actual.

### Corregido
- Los enlaces magnet inválidos se rechazan antes de activar el backend torrent.
- Un mismatch de SHA256 ahora hace fallar la descarga en vez de solo imprimir el hash calculado.

## [1.6.0] - 2026-02-28

### Añadido
- **App Nativo macOS (SwiftUI):** Aplicación macOS nativa completamente rediseñada con integración profunda al sistema.
  - Manejadores de esquema de URL (`kget://`, `magnet:`)
  - Asociaciones de archivo (`.torrent`)
  - Integración con barra de menú con acciones rápidas
  - Soporte para el menú de Servicios de macOS
  - Notificaciones nativas
  - Instalador DMG arrastrar-y-soltar con guía visual (cajas, flecha, texto de instrucción)
- **GUI Multiplataforma Mejorada:** Gran renovación visual para la GUI basada en egui (Linux/Windows).
  - Lista de descargas con seguimiento de múltiples descargas simultáneas
  - Badge TURBO para modo de descargas paralelas
  - Badge ISO para archivos ISO con verificación automática de integridad
  - Barra de progreso multi-segmento mostrando conexiones paralelas (C1, C2, C3, C4)
  - Barra de progreso de verificación con tema púrpura y animación de escudo
  - Indicador de conexiones (4x) para modo turbo
  - Visualización de velocidad y ETA en tiempo real
  - Estado vacío con iconos de protocolo
  - Entrada de URL en línea única con controles integrados
  - Diseño compacto con nombres de archivos y URLs truncados
  - Dimensionamiento y alineación adecuados de botones
- **Mejoras Visuales:**
  - Tema oscuro mejorado con mejor contraste
  - Efectos de brillo animados en las barras de progreso
  - Badges e iconos coloreados por estado
  - Tipografía y espaciado mejorados
  - Fondo del instalador DMG con tema oscuro, cajas redondeadas, flecha chevron y texto de instrucción

### Cambiado
- **Script de Build:** Ahora cierra automáticamente las instancias de KGet en ejecución antes de compilar
- **Script de Build:** Compila el bundle de la app en `/tmp` para evitar que los atributos extendidos de iCloud interfieran con la firma de código
- **Seguimiento de Progreso:** Eliminado el límite artificial del 99%, ahora muestra progreso preciso de 0-100%
- **Verificación SHA256:** Usa CommonCrypto nativo en macOS con progreso en tiempo real
- **Progreso de Descarga Avanzada:** Ahora usa reporte de progreso vía stdout en lugar de monitoreo de tamaño de archivo

### Corregido
- Barra de progreso atascada en 90% en modo de descarga avanzada
- Barra de progreso "temblando" (saltos erráticos) durante descargas avanzadas debido a conflicto entre monitoreo de tamaño de archivo y progreso vía stdout
- Progreso de verificación sin mostrar feedback hasta la finalización
- Firma de código fallando en macOS debido a que iCloud añade atributos extendidos (`com.apple.FinderInfo`, `com.apple.provenance`)
- Iconos del instalador DMG desalineados con las cajas de fondo

## [1.5.2] - 2025-12-19

### Añadido
- **Manejo Inteligente de ISO**: Detección automática de archivos `.iso` mediante URL y tipo MIME.
- **Prevención de Corrupción**: Los archivos ISO ahora omiten las capas de descompresión/optimización para garantizar la integridad binaria 1:1.
- **Verificación de Integridad**: Se agregó una verificación opcional de suma de comprobación SHA256 al final de las descargas de ISO.

### Corregido
- **Optimización de Memoria y Disco**: Se refactorizó `AdvancedDownloader` para usar escritas en stream con `BufWriter`, reduciendo drásticamente el uso de RAM y evitando problemas de 100% de tiempo activo del disco.
- **Confirmación de Verificación**: Se corrigió un error por el cual la verificación de integridad se ejecutaba automáticamente en modo avanzado; ahora el programa solicita confirmación al usuario correctamente.
- **UI/UX**: Se limpió la salida de la terminal durante las descargas paralelas para una experiencia de barra de progreso más fluida.
- Se corrigió el error del compilador Rust `E0382` con respecto a la propiedad (ownership) del tipo `Mime` en `download.rs`.
- Se mejoró la seguridad de escritura de chunks paralelos para archivos binarios pesados.

## [1.5.1] - 2025-12-18

### Añadido
- Feature opcional `gui` en Cargo para que las dependencias de la interfaz gráfica sean opcionales; compile con `--features gui` para habilitar el soporte de GUI.
- Funciones de conveniencia de alto nivel: `kget::download(...)` y `kget::advanced_download(...)` para facilitar el uso como biblioteca.
- `create_progress_bar_factory(...)` exportado para permitir que los consumidores creen barras de progreso `indicatif`.
- Ejemplo `examples/lib_usage.rs` demostrando el uso de la biblioteca.
- Instrucciones de desarrollo Docker e integración `docker-compose` para simplificar la compilación, pruebas y contribuciones.

### Cambiado
- Actualizado README y `LIB.md` con instrucciones de uso de la biblioteca y ejemplos.
- `CONTRIBUTING.md` y traducciones actualizadas con el flujo de trabajo para colaboradores a través de Docker.
- División del código GUI: se agregó el módulo `gui_types` para que las compilaciones CLI funcionen sin la feature de GUI.

### Corregido / Varios
- Pequeñas correcciones en la documentación y actualizaciones de traducción (PT-BR/ES).

## [1.5.0] - 2025-05-26

### Añadido
- Nuevo crate público de Rust: KGet ahora puede ser usado como una biblioteca en tus propios proyectos Rust, haz clic [aquí](LIB.es.md) para saber más.
- Interfaz gráfica mejorada: fuentes más grandes, mejor diseño y controles más intuitivos.
- Integración con el portapapeles para fácil pegado de URLs.
- Botones de descarga y cancelación ahora siempre visibles y funcionales en la interfaz gráfica.
- **Modo interactivo:** Ejecuta `kget --interactive` para una experiencia tipo REPL con comandos como `download <url> [output]`, `help` y `exit`.

### Cambiado
- Proyecto renombrado de "KelpsGet" a "KGet" para simplicidad y consistencia.
- Esquema de versionado actualizado de 0.1.4 a 1.5.0 para permitir actualizaciones menores más frecuentes y seguimiento de versiones más claro.
- Lista de características movida del README al CHANGELOG para mantenimiento más fácil y mantener el README conciso.

### Eliminado
- Sección de características redundantes o excesivamente detalladas del README (ahora ver el CHANGELOG para todas las características).

## [0.1.4] - 2025-05-22

### Añadido
- Interfaz Gráfica de Usuario (GUI) para descargas más fáciles.
- Soporte para descarga FTP.
- Soporte para descarga SFTP (autenticación por contraseña y clave).
- Soporte para descarga de torrent vía enlaces magnet (integración con el daemon Transmission).
- Instrucciones detalladas para configuración del daemon Transmission en el README.

### Cambiado
- Refinada determinación de la ruta de salida para alinear comportamiento con `wget`.
- Asegurado que `final_path` sea siempre absoluto para evitar errores "Archivo o directorio no encontrado" en CWD.
- Actualizado README en inglés, portugués y español para reflejar todas las nuevas características e instrucciones de configuración.

### Corregido
- Resuelto error "Archivo o directorio no encontrado" al descargar sin `-O` asegurando rutas absolutas.
- Corregido `validate_filename` para verificar solo el nombre base del archivo, no la ruta completa.
- Resueltos problemas potenciales con `map_err` en `main.rs` para descargas de torrent y HTTP.

## [0.1.3] - 2025-03-11

### Añadido
- Modo de descarga avanzado con chunks paralelos y capacidad de reanudación
- Soporte automático de compresión (gzip, brotli, lz4)
- Sistema de caché inteligente para descargas repetidas más rápidas
- Limitación de velocidad y control de conexión
- Soporte de documentación en múltiples idiomas

### Cambiado
- Mejorado manejo de errores y retroalimentación del usuario
- Mejorada barra de progreso con información más detallada
- Optimizado uso de memoria para descargas de archivos grandes
- Actualizado sistema de configuración de proxy

### Corregido
- Corregido problemas de autenticación de proxy
- Resuelto problemas de creación de directorio de caché
- Corregido manejo de nivel de compresión
- Corregido manejo de ruta de archivo en Windows

### Seguridad
- Añadido manejo seguro de conexión proxy
- Mejorada validación de URL
- Mejorado saneamiento de nombre de archivo
- Añadida verificación de espacio antes de las descargas

## [0.1.2] - 2025-03-10

### Añadido
- Soporte para proxy (HTTP, HTTPS, SOCKS5)
- Autenticación de proxy
- Nombrado personalizado de archivo de salida
- Detección de tipo MIME

### Cambiado
- Mejorado cálculo de velocidad de descarga
- Mejorada visualización de la barra de progreso
- Mejores mensajes de error
- Documentación actualizada

### Corregido
- Corregido problemas de timeout de conexión
- Resuelto problemas de permisos de archivo
- Corregido análisis de URL
- Corregida visualización de la barra de progreso en Windows

## [0.1.1] - 2025-03-09

### Añadido
- Modo silencioso para integración con scripts
- Barra de progreso básica
- Visualización del tamaño del archivo
- Seguimiento de velocidad de descarga

### Cambiado
- Mejorado manejo de errores
- Mejorada interfaz de línea de comandos
- Mejor manipulación de archivos
- Instrucciones de instalación actualizadas

### Corregido
- Corregido problemas de manipulación de ruta
- Resuelto problemas de permisos
- Corregida visualización de progreso
- Corregido comportamiento de sobrescritura de archivo

## [0.1.0] - 2025-03-08

### Añadido
- Lanzamiento inicial
- Funcionalidad básica de descarga de archivo
- Interfaz de línea de comandos
- Manejo básico de errores
- Soporte multiplataforma
