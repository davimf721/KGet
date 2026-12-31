# App de escritorio de KGet (Linux y Windows)

[English](../docs/DESKTOP.md) | [Português (Brasil)](DESKTOP.pt-BR.md) | **Español**

La app de escritorio es una ventana para el motor de descargas de KGet: los mismos protocolos, historial, reglas y
configuración que la línea de comandos `kget`, con la que comparte `config.json` y `history.db`. Funciona en Linux y
Windows. En macOS, usa la app nativa (`KGet-<versión>-macOS-Native.dmg`).

La app está en inglés; los nombres de botones y campos aparecen aquí como en la pantalla.

![La ventana principal: la barra lateral, el campo de URL y las tarjetas de descarga](../docs/images/desktop-main-light.png)

- [Instalación](#instalación)
- [La ventana principal](#la-ventana-principal)
- [Añadir una descarga](#añadir-una-descarga)
- [Las tarjetas de descarga](#las-tarjetas-de-descarga)
- [Programación y ancho de banda](#programación-y-ancho-de-banda)
- [Bandeja y notificaciones](#bandeja-y-notificaciones)
- [Historial](#historial)
- [Torrents](#torrents)
- [Reglas y etiquetas](#reglas-y-etiquetas)
- [Settings](#settings)
- [Inicio de sesión en servidores FTP, SFTP, WebDAV y HTTP](#inicio-de-sesión-en-servidores-ftp-sftp-webdav-y-http)
- [Descargas sin terminar después de reiniciar](#descargas-sin-terminar-después-de-reiniciar)
- [Usar la app con el daemon](#usar-la-app-con-el-daemon)
- [Cuando termine la cola](#cuando-termine-la-cola)
- [Enlaces kget://](#enlaces-kget)
- [Límites conocidos](#límites-conocidos)

## Instalación

Cada versión en la [página de Releases](https://github.com/davimf721/KGet/releases) trae estos archivos de la app
(`<versión>` es el número de la versión):

| Sistema | Archivo | Qué hace |
|---------|---------|----------|
| Windows | `KGet-<versión>-windows-x64.msi` | Instalador: la app (`kget-gui.exe`) y el comando `kget`, un acceso directo en el menú Inicio, el manejo de los enlaces `kget://` y, si quieres, `kget` en el PATH |
| Windows | `kget-<versión>-windows-x64-gui.exe` (o `.zip`) | Solo la app, sin instalar nada |
| Linux (Debian, Ubuntu) | `kget_<versión>_amd64.deb` | Los dos programas, la entrada en el menú y el manejo de los enlaces `kget://`: `sudo apt install ./kget_<versión>_amd64.deb` |
| Linux (cualquiera) | `KGet-<versión>-x86_64.AppImage` | La app en un solo archivo: hazlo ejecutable con `chmod +x` y ejecútalo |
| Linux (cualquiera) | `kget-<versión>-linux-x64-gui` (o `.tar.gz`) | Solo la app, como ejecutable simple |

En Windows, los gestores de paquetes también instalan la app:

- **Scoop:** `scoop bucket add kget https://github.com/davimf721/scoop-kget` y después `scoop install kget`. Instala
  `kget` y la app (menú Inicio, en Scoop Apps), pero no registra los enlaces `kget://`.
- **winget:** `winget install davimf721.KGet` instala el `.msi`, con los enlaces `kget://`. El paquete está en
  revisión ([winget-pkgs#509773](https://github.com/microsoft/winget-pkgs/pull/509773)) y no está disponible hasta
  que lo acepten.

El ejecutable es `kget-gui`. Un `kget` compilado desde el código fuente con `--features gui` abre la misma ventana con
`kget --gui`. `kget-gui --doctor` muestra la versión, el sistema, la carpeta de configuración y las herramientas
auxiliares encontradas, como `kget --doctor`.

En Linux, el `.deb` recomienda `zenity` y `xdg-desktop-portal` (los usan el selector de carpeta y los diálogos de
error) y `xdg-utils` (para abrir archivos y carpetas).

## La ventana principal

<img src="../docs/images/desktop-sidebar.png" alt="La barra lateral: los filtros con sus contadores, Rules &amp; Tags, Settings y el estado de la cola" width="180">

La barra lateral, a la izquierda, tiene:

- **Library**: All Downloads, Active, Completed y Failed, cada uno con su número. Filtran las tarjetas de descarga,
  incluidas las [guardadas de la sesión anterior](#descargas-sin-terminar-después-de-reiniciar) y los trabajos del
  daemon. Active también cuenta las descargas en cola y pausadas; Failed también cuenta las canceladas.
  **History** es el [historial](#historial) de todas las descargas que KGet registró, desde la app o la
  línea de comandos.
- **Organize**: [Rules & Tags](#reglas-y-etiquetas) y [Settings](#settings).
- Abajo: dónde se ejecutan las descargas ("Downloads run in this app" o "Downloads run in the daemon"), el
  límite de velocidad vigente (ver [Programación y ancho de banda](#programación-y-ancho-de-banda)), el interruptor
  **Metered network**, con el daemon [qué pasa cuando termine la cola](#cuando-termine-la-cola), **Suggest copied
  links** y el botón de tema Light/Dark.

La barra de estado, al pie, cuenta las descargas en curso, en cola y completadas. Cuando una descarga terminó, también
tiene **Clear Completed**, que quita de la lista todas las tarjetas terminadas: completadas, con fallo y canceladas
(el historial las conserva).

Cuando sale un KGet más nuevo, la barra de estado también muestra un aviso, "KGet 1.10.0 is available", con dos botones:

- **Update** descarga la versión nueva y la comprueba mientras sigues usando KGet; **Cancel** no deja nada atrás.
  Después, **Restart to Update** cierra KGet, pone la versión nueva en su lugar y lo abre otra vez. Windows o Linux puede
  pedir permiso o tu contraseña. Las descargas que se ejecutan en la app se detienen, y **Resume** las continúa; un
  daemon se inicia de nuevo con su cola. Si la actualización falla, se abre la versión antigua y dice el motivo. Cuando
  la actualización viene de otro lugar, como el AUR o `cargo install`, el botón es **How to Update** y muestra el comando.
  Instalado con el `.msi` de Windows o winget, KGet no se actualiza mientras otro `kget` de la misma instalación esté
  abierto, y la ventana muestra qué cerrar. La extensión del navegador mantiene uno abierto: cierra el navegador para
  actualizar.
- **×** oculta el aviso hasta el próximo inicio.

El texto del aviso es un enlace a la página de la versión, con las novedades. No se descarga nada antes de que hagas
clic en **Update**. La app pregunta a GitHub como máximo una vez al día, a través del proxy de [Settings](#settings), y
recuerda la respuesta en `update-check.json` en la carpeta de configuración. **Updates**, en Settings, desactiva la
consulta (`gui.check_updates`); `kget --check-update` pregunta desde la línea de comandos.

KGet se abre una sola vez: abrirlo de nuevo (o abrir un enlace `kget://`, o un archivo que abres con él) trae al
frente la ventana abierta, muestra la pestaña Downloads y pone el enlace en su campo de URL.

## Añadir una descarga

Pon un enlace en el campo de URL, arriba, y pulsa **Download** (o Enter). El campo acepta enlaces `http://`,
`https://`, `ftp://`, `sftp://`, `webdav://`, `webdavs://` y `magnet:`, páginas de video, modelos de Hugging Face y de
Ollama (`hf://`, `ollama://`) y la ruta de un archivo `.torrent` o Metalink. Las páginas de video necesitan
[yt-dlp](https://github.com/yt-dlp/yt-dlp) instalado (el `.deb` solo lo sugiere).

Otras formas de llenar el campo:

- **Paste**, junto al campo, pone el texto que tenga el portapapeles.
- Ctrl+V, cuando ningún campo de texto tiene el foco, toma un enlace `http(s)://`, `ftp://`, `sftp://`,
  `webdav(s)://` o `magnet:?`.
- Arrastrar a la ventana un archivo `.torrent`, `.meta4` o `.metalink`: su ruta va al campo. Cualquier otro archivo
  de texto de hasta 64 KiB se lee en busca del primero de esos enlaces (un acceso directo `.url` de Windows,
  `.desktop` de Linux o `.webloc` de macOS, una lista simple).
- **Suggest copied links** (barra lateral): con la app abierta, un enlace `http(s)://`, `ftp://`, `sftp://`,
  `webdav(s)://` o `magnet:?` copiado en cualquier lugar muestra la barra "Link copied to the clipboard" con un botón
  **Download**. La elección se guarda en `config.json` (`gui.clipboard_monitor`).

Un enlace que llega de afuera solo va al campo: la descarga empieza cuando pulsas Download.

La fila bajo el campo define la descarga:

- **Save to**: la carpeta. Haz clic para elegir otra; la app la recuerda (`gui.download_dir`). Sin ella, empieza en
  la carpeta del daemon (`daemon.download_dir`), si está definida, si no en la carpeta Descargas del sistema.
- **Turbo**: varias conexiones a la vez, reanudable (`kget -a`). Activado por defecto.
- **Verify** (activado por defecto): comprueba el SHA-256 del archivo al terminar. Sin un checksum esperado, solo se
  calculan los archivos ISO. Activado, muestra un campo **SHA256** para el checksum esperado, y una diferencia hace
  fallar la descarga y borra el archivo, también en FTP y SFTP.
- **Start**: vacío empieza ahora; `03:00` empieza la próxima vez que el reloj marque las 03:00; `2026-12-20 03:00`
  ese día (ver [Programación](#programación-y-ancho-de-banda)).
- **Tags**: separadas por comas, se guardan en el historial como `--tag`.
- Para un torrent, **Choose Files…** (ver [Torrents](#torrents)).
- Para un enlace `http` o `https` a un `.zip`, **Show Files…** lista lo que hay dentro, con el tamaño de cada archivo
  y el total, sin descargar el archivo entero. **Cancel** detiene la lectura. La vista previa fue una contribución de
  [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).

### Enlaces con patrón

Un enlace como `https://example.com/f[01-10].zip` o `https://example.com/{us,eu}/f.zip` vale por varios archivos (los
patrones de `kget --glob`: `[01-10]`, `[a-z]`, `[1-9:2]`, `{us,eu}`, hasta 10.000 archivos). El formulario dice cuántos
son y los lista antes de empezar, y **Download** los añade todos, cada uno con su archivo. **Start** y **Tags** valen
para todos; **SHA256** es para un solo archivo. Un patrón que no se puede usar dice el motivo. Marca **Download the link
exactly as written** cuando los corchetes o las llaves son parte del nombre.

Sin el daemon, la app hace 8 descargas a la vez y las demás esperan como Queued. Con él, vale el límite del daemon
(`daemon.max_concurrent`), y los archivos tienen que ir dentro de su carpeta.

Los patrones fueron una contribución de [yehia2amer](https://github.com/yehia2amer)
([#14](https://github.com/davimf721/KGet/pull/14)).

## Las tarjetas de descarga

![Tarjetas de descarga: descargando con el gráfico de velocidad, completada con su SHA256, fallida con su error y en pausa](../docs/images/desktop-cards.png)

Cada descarga es una tarjeta con su nombre, su tipo (TORRENT, ISO, TURBO), su estado y su enlace. Una descarga en
curso muestra la barra de progreso, el porcentaje, un pequeño gráfico de velocidad, la velocidad y el tiempo
restante. Los botones dependen del estado:

| Estado | Botones |
|--------|---------|
| Downloading, Verifying | Cancel |
| Queued | Remove |
| Completed | Open, Show in Folder, Remove; Copy SHA256 cuando se verificó |
| Failed, Cancelled | Retry, Remove (Log In en lugar de Retry cuando el servidor rechazó el inicio de sesión) |
| Paused | Resume, Remove |

Toda tarjeta tiene **Copy URL**. Una tarjeta con fallo muestra su error, con **Copy Error** para copiar el texto
entero. Cuando el [comando de una regla](#reglas-y-etiquetas) se ejecutó después de la descarga, la tarjeta lo dice
("Rule 'Notify' ran notify-send") o, en color de aviso, por qué falló; pasar el puntero sobre la línea muestra el
final de lo que imprimió.

Cancel, Pause All y Quit conservan lo descargado: Retry y Resume continúan desde el archivo parcial (`.part`, y el
estado `.kget` de una descarga turbo) en lugar de empezar de nuevo.

## Programación y ancho de banda

**Start** en la fila de añadir retrasa una descarga: la tarjeta dice "Starts 03:00" (Queued) y la descarga espera en
la cola hasta esa hora. Una descarga programada que vuelve
[después de reiniciar](#descargas-sin-terminar-después-de-reiniciar) aparece como Paused: Resume mantiene la hora si
todavía no llegó.

<img src="../docs/images/desktop-bandwidth.png" alt="La parte inferior de la barra lateral: límite de 2.0 MB/s del perfil Daytime, cuándo cambia y la opción Metered network" width="180">

El pie de la barra lateral muestra el límite de velocidad vigente: "No speed limit", "Limit 2.0 MB/s" con el perfil
horario vigente, y cuándo cambia la próxima vez. En modo de red medida, muestra "Metered network: 256 KB/s" o
"Metered network: downloads paused". Los perfiles y la configuración de red medida están en la sección `bandwidth` de
`config.json`, los mismos que usan el daemon y `kget queue throttle` (ver
[Daemon y cola](README.es.md#daemon-y-cola) en el README).

**Metered network** activa y desactiva el modo de red medida: las descargas bajan al límite de ese modo, o se pausan,
según diga `bandwidth.metered`. El límite de velocidad por descarga está en [Settings](#settings).

## Bandeja y notificaciones

En Windows, y en los escritorios Linux con bandeja, KGet pone un icono en la bandeja del sistema. Su menú muestra
cuántas descargas están activas y tiene **Open KGet**, **Pause All** y **Quit KGet**; un clic izquierdo abre la
ventana.

![El menú de la bandeja en Xfce: 2 descargas activas, Open KGet, Pause All y Quit KGet](../docs/images/desktop-tray.png)

Cerrar la ventana entonces mantiene KGet en la bandeja, y las descargas siguen (una notificación lo avisa la primera
vez). **Quit KGet** cierra la app. Cuando las descargas se ejecutan en la app y alguna está en curso o en cola, la
app pregunta antes, porque salir las detiene; lo descargado se conserva, y vuelven a la lista la próxima vez que
abras KGet. Con el daemon no pregunta: sus descargas siguen.

Sin bandeja (ver [Límites conocidos](#límites-conocidos)), cerrar la ventana cierra la app, con la misma pregunta.

La app muestra una notificación del sistema cuando una descarga termina o falla.

## Historial

![El historial con el campo de búsqueda y los filtros adicionales abiertos](../docs/images/desktop-history.png)

**History**, en la barra lateral, lista las descargas registradas, de la más nueva a la más antigua, con los filtros de
`kget --history`. Las horas son las del reloj del ordenador. Muestra como máximo 500 a la vez y avisa "(first 500
shown)" cuando hay más.

- un campo de búsqueda (URL o nombre del archivo) y el estado (Completed, Failed, Cancelled, Handed off);
- el orden: más nuevas, más antiguas, más grandes, más pequeñas, nombre, más rápidas;
- **More Filters**: tipo (`video`, `iso,zip`...), dominio, protocolo, etiquetas y desde/hasta (`7d`, una fecha...).

Cada entrada tiene **Download Again** (la empieza de nuevo en la carpeta actual), **Copy URL**, **Show in Folder** y
**Open** cuando el archivo está, y **Remove**, que la quita del historial y deja el archivo. **Reload** vuelve a leer
el historial; también aparecen las descargas de la línea de comandos.

Un elemento marcado con **link saved without its secret** tenía un token, clave o contraseña en el enlace, que KGet no
guarda, por seguridad. **Download Again** pide entonces el enlace: cópialo otra vez del sitio y pulsa **Paste Link**.
**Copy URL** lo copia con `***`, y esa copia no descarga. Tras una actualización que limpió enlaces antiguos, la app
dice una vez cuántos fueron. La opción está en [Settings](#settings), **Privacy**.

## Torrents

Los torrents se descargan en la propia app (el cliente BitTorrent integrado). Para un enlace magnet o un archivo
`.torrent`, **Choose Files…** lee la lista de archivos (del swarm, en el caso de un magnet) y deja marcar los
archivos a descargar, como `--select`; **All** y **None** marcan todo o nada.

Con el cliente integrado, un archivo que no elegiste puede aparecer igual en la carpeta de la descarga, a veces con su
tamaño completo: las piezas de un torrent cruzan el límite entre archivos, así que la pieza que comparte con un archivo
elegido también se escribe en él. Solo esa pieza ocupa espacio en sistemas de archivos con archivos dispersos (APFS,
ext4, Btrfs, NTFS). En exFAT, FAT32 (muchas memorias USB y tarjetas de memoria) o HFS+ (discos externos antiguos de
Mac) el archivo ocupa su tamaño completo, así que elige una carpeta en otro sistema de archivos o reserva ese espacio.
Los archivos no elegidos se pueden borrar cuando terminan la descarga y el compartir: la pieza compartida hace falta
para sembrar o verificar el torrent de nuevo.

![La ventana Choose Files con algunos archivos del torrent marcados](../docs/images/desktop-torrent-files.png)

La tarjeta de un torrent en curso muestra los peers, la velocidad de subida y la proporción. **Swarm** abre los
detalles (**Hide Swarm** los cierra): peers, seeders y leechers, velocidades, descargado y subido, proporción,
tiempo compartiendo, archivos y tracker.

Cuando un torrent no recibe nada durante 15 segundos, su tarjeta dice el motivo y desde hace cuánto: nadie envió
todavía la lista de archivos del enlace magnet, no se encontraron peers, ningún peer responde (la red puede bloquear
BitTorrent, o los peers están desconectados), o hay un peer conectado que no envía nada. KGet se conecta de nuevo
solo; no hay que pulsar nada.

## Reglas y etiquetas

**Rules & Tags** muestra y cambia las reglas inteligentes, como `kget --rules`. Ordenan las descargas en carpetas y
les ponen etiquetas por dominio, extensión, categoría, protocolo, tipo MIME, patrón de URL o tamaño.

![La lista de reglas y el formulario New rule](../docs/images/desktop-rules.png)

- **Organize downloads** activa o desactiva las reglas; **Built-in rules** activa las reglas que trae KGet, listadas
  debajo de las tuyas y aplicadas después de ellas.
- **Add Rule** abre el formulario: **When** (dominios, extensiones, categorías, protocolos, tipos MIME, glob o regex
  de URL, tamaño mínimo y máximo) y **Then** (carpeta, como `ISOs/{domain}/{date:%Y-%m}`, etiquetas, conexiones,
  límite de velocidad, extraer, rechazar sin checksum, un comando que ejecutar).
- Cada regla se puede desactivar, editar, mover arriba o abajo (vale la primera que coincida) o borrar.
- **Test a URL** muestra con qué regla coincide un enlace y adónde iría el archivo, como `kget --rules test`. No
  consulta al servidor, así que las reglas por tipo MIME o tamaño nunca coinciden en la prueba.

Los cambios se guardan en `config.json` al momento. Si las reglas cambiaron fuera de la app desde que la pestaña las
leyó, el cambio se rechaza y la pestaña las recarga. Las etiquetas escritas en la fila de añadir se guardan junto
con las de la regla que coincida.

**Run** ejecuta un programa cuando se guarda la descarga que coincide con la regla, como `run` en `kget --rules add`.
Escribe el programa y sus argumentos en una línea, separados como los separa la línea de comandos (las comillas agrupan
palabras); el formulario muestra la lista que entendió, `program: notify-send [Downloaded] [{path}]`. En Windows, pon
entre comillas simples una ruta con barras invertidas (`'C:\Tools\scan.exe' {path}`): fuera de las comillas la barra
invertida desaparece, y el formulario avisa cuando pasa; entre comillas dobles todavía escapa el carácter siguiente, así
que `\\servidor\carpeta` perdería una. En los argumentos, `{path}` es el archivo guardado, `{name}` su nombre, `{url}`
el enlace (sin usuario ni contraseña) y `{size}` su tamaño en bytes. El programa se ejecuta sin shell (`$VAR`, `|` y `;`
no significan nada), en la carpeta del archivo, sin entrada, y se detiene después de **Run time limit** segundos (600 si
está vacío, como máximo 3600). No se ejecuta cuando el archivo se omitió (un duplicado, o un archivo que se dejó como
estaba). Un programa que falla es un aviso en la tarjeta de la descarga, nunca una descarga fallida. El formulario
rechaza lo que rechaza `kget --rules add`: un marcador desconocido, un marcador como programa, un tiempo límite sin
comando.

## Settings

![La pestaña Settings](../docs/images/desktop-settings.png)

**Settings** reúne opciones que la línea de comandos guarda con `kget --save-config`, y dos de la propia app:

- **Proxy**: activado o no, tipo (HTTP, HTTPS, SOCKS5), host, puerto, usuario y contraseña. La contraseña va al
  llavero del sistema, nunca a `config.json`.
- **Speed**: el límite de velocidad de cada descarga (`500K`, `2MB`, `1.5G`; vacío para ninguno) y las conexiones de
  una descarga turbo (de 1 a 32).
- **Torrent**: el puerto de escucha. Vacío es automático: el primero libre de 6881 a 6889 y, después, cualquiera libre.
  Un puerto definido aquí es el único usado, así que los torrents van de uno en uno.
- **Downloads folder**, con **Browse…**: la carpeta de **Save to** de la app (`gui.download_dir`, que
  `--save-config` no guarda).
- **Privacy**: **Send Referer automatically** (`optimization.auto_referer`, activado por defecto). Le dice al sitio que
  la descarga viene de su propia dirección; algunos sitios rechazan las descargas sin eso.
  **Hide secrets in links** (`privacy.hide_link_secrets`, activado por defecto) muestra y guarda `***` en lugar de un
  token, clave o contraseña del enlace. El coste: un archivo así no se puede volver a descargar desde el historial.
  Activar la opción pide confirmación, porque también limpia los enlaces ya guardados, en el momento y sin vuelta
  atrás. Desactivarla conserva enteros los enlaces nuevos y no recupera los antiguos.
- **Updates**: **Look for a new version of KGet once a day** (`gui.check_updates`, activado por defecto), para el
  aviso en la [barra de estado](#la-ventana-principal).

**Save** las escribe en `config.json`; **Revert** descarta los cambios. Si alguna de estas opciones cambió fuera de
la app desde que la pestaña la leyó, guardar se rechaza y la pestaña se recarga. Las descargas iniciadas después de
guardar usan la nueva configuración; con el daemon, ver [Usar la app con el daemon](#usar-la-app-con-el-daemon).

## Inicio de sesión en servidores FTP, SFTP, WebDAV y HTTP

Cuando un servidor rechaza el inicio de sesión (o pide uno), la descarga falla y se abre la ventana **Log In**:
escribe usuario y contraseña y pulsa **Log In**, y la descarga vuelve a empezar con ellos. El botón **Log In** de la
tarjeta abre la ventana otra vez.

![La ventana Log In con un usuario escrito y la casilla del keychain](../docs/images/desktop-login.png)

- **Save the password in the system keychain** guarda la contraseña (en el Administrador de credenciales de Windows,
  o en el Secret Service en Linux) cuando el servidor la acepta. Usa la misma entrada que `kget --credentials add`,
  como `ftp://alice@files.example.com`.
- Cuando el llavero ya tiene una contraseña para ese servidor, la ventana llena el usuario; deja la contraseña vacía
  para usar la guardada.
- Un enlace FTP, SFTP o WebDAV con el usuario (`ftp://alice@host/archivo`) encuentra solo la contraseña guardada,
  como en la línea de comandos. HTTP no lee el llavero por sí solo: la ventana se abre cuando el servidor responde
  401, con la contraseña guardada ofrecida.
- SFTP también prueba el agente SSH y tus claves antes de pedir contraseña. La primera vez que te conectas a un
  servidor, su clave se añade a `~/.ssh/known_hosts`; una clave que cambie después se rechaza.

Una contraseña escrita sin guardar queda en memoria, para esa descarga (con el daemon, en el archivo de cola privado
del daemon hasta que se quite el trabajo). Nunca va a la lista de
[descargas sin terminar](#descargas-sin-terminar-después-de-reiniciar) de la app, así que después de reiniciar
inicias sesión de nuevo (o guardas la contraseña la primera vez).

## Descargas sin terminar después de reiniciar

Cuando las descargas se ejecutan en la app, las que no terminaron (en cola, en curso, pausadas, con fallo o
canceladas) vuelven cuando abres KGet de nuevo: aparecen como Paused (las Failed y Cancelled conservan su estado), y
**Resume** o **Retry** continúa cada una desde su archivo parcial.

La lista se guarda en `gui-downloads.json` en la carpeta de configuración (`%APPDATA%\kget` en Windows,
`~/.config/kget` en Linux). No guarda contraseñas. Las descargas del daemon no se guardan ahí; el daemon tiene su
propia cola.

## Usar la app con el daemon

Si `kget daemon` está en ejecución cuando se abre la app, las descargas van a la cola del daemon: la barra lateral
dice "Downloads run in the daemon", y las descargas siguen con la ventana y la app cerradas. Los trabajos del
daemon en cola, en curso y terminados aparecen como tarjetas, incluidos los añadidos por otros clientes, como
`kget queue add`.

- La app nunca inicia el daemon. Inícialo con `kget daemon` antes de abrir la app (ver
  [Daemon y cola](README.es.md#daemon-y-cola) en el README).
- El daemon solo guarda dentro de su carpeta (`daemon.download_dir`, la carpeta Descargas del sistema por defecto),
  y la app avisa cuando **Save to** está fuera de ella. Un daemon iniciado con `--allow-outside-download-dir` guarda
  en cualquier lugar.
- Guardar en Settings o en Rules & Tags hace que el daemon vuelva a leer `config.json` (como `kget daemon reload`):
  las descargas que inicie después usan las nuevas reglas, etiquetas, ancho de banda y opciones. Solo su sección
  `daemon` (carpeta, concurrencia) espera a un reinicio. Si el daemon no puede volver a leer el archivo, la app lo
  avisa.
- Si el daemon se detiene, la app lo avisa y ejecuta ella misma las descargas nuevas. Retry o Resume en una tarjeta
  del daemon le pregunta de nuevo al daemon: cuando responde, la app vuelve a usarlo (una descarga nunca se inicia dos
  veces).

Sin el daemon, las descargas se ejecutan en la app ("Downloads run in this app") y se detienen cuando la cierras.

## Cuando termine la cola

![La ventana When the queue finishes con Shut down elegido y la cuenta atrás con Cancel](../docs/images/desktop-when-done.png)

Con el daemon, el pie de la barra lateral dice qué hace el daemon cuando no quede ninguna descarga en cola,
programada, en curso o en pausa: "When done: nothing", "When done: shut down (once)". **Change** abre la ventana
**When the queue finishes**, la misma opción que `kget queue when-done`:

- **Nothing**, **Shut down the computer**, **Put the computer to sleep** o **Run a command**. Un comando es el
  programa y sus argumentos en una línea, separados como los separa la línea de comandos; se ejecuta sin shell
  (`$VAR`, `|` y `;` no significan nada) y se detiene a los 10 minutos.
- **Every time the queue finishes** mantiene la elección; si no, pasa una vez y vuelve a Nothing.

El daemon guarda la elección, así que pasa aunque la app esté cerrada, y después de reiniciar el daemon. Sin el
daemon no aparece esa línea: las descargas que se ejecutan en la app se detienen cuando la cierras.

Apagar y suspender esperan 60 segundos antes (por defecto). Mientras tanto, una barra encima de todas las pestañas dice
"Shutting down in 42 s" (o "Going to sleep") con **Cancel**, y la app pide al sistema que llame la atención sobre su
ventana. `kget queue when-done cancel` también la detiene, igual que guardar una nueva elección. Cuando la acción falló
la última vez (el sistema la rechazó, el comando falló), pasar el puntero sobre la línea de la barra lateral muestra el
motivo; el daemon también lo escribe en `daemon.log`.

## Enlaces kget://

El instalador de Windows y el `.deb` registran el esquema `kget://`, así que enlaces como
`kget://download?url=<enlace con percent-encoding>` (y la forma antigua `kget://host/ruta`, leída como
`https://host/ruta`) abren KGet con el enlace en el campo de URL. La descarga solo empieza cuando pulsas Download.

## Límites conocidos

- **Nombres en otras escrituras**: los nombres de archivo en chino, japonés, coreano, árabe, hebreo, tailandés e hindi se
  dibujan con una fuente del sistema. En Linux, instala una si aparecen como cuadrados (como `fonts-noto-cjk`). Las letras
  árabes y hebreas aparecen de izquierda a derecha y sin unir; las del hindi tampoco se unen.
- **Bandeja en Linux**: el icono necesita un escritorio con bandeja del sistema (KDE, Xfce, Cinnamon, MATE, el GNOME
  de Ubuntu). El GNOME estándar necesita la extensión AppIndicator. Sin bandeja, cerrar la ventana cierra KGet.
- **Arrastrar enlaces desde el navegador**: la ventana solo recibe archivos. Arrastrar un enlace de una página no hace
  nada, y en Wayland nada de lo que se suelta llega a la app. Copia el enlace (con **Suggest copied links** activado,
  la app lo ofrece) o pégalo con Ctrl+V.
- El AppImage y los ejecutables simples no registran los enlaces `kget://`; el `.deb` y el instalador de Windows sí.
