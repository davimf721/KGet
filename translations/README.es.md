<img width="1000" height="500" alt="KGet Banner" src="https://github.com/user-attachments/assets/d0888e3f-90a2-42d6-a9aa-b216dc36f1f4" />

# KGet v1.11.0

**Un gestor de descargas rápido y moderno escrito en Rust.**  
HTTP/HTTPS · FTP/SFTP · WebDAV · BitTorrent · Metalink · yt-dlp · Hugging Face · Ollama · CLI · TUI · GUI · MCP · Biblioteca

[English](../README.md) | [Português](README.pt-BR.md) | [Español](README.es.md)


> **1.11** hace más segura la reanudación: una descarga reanudada ya no termina como completa con parte del archivo
> faltante, y cada grabación de una transmisión en vivo queda en un archivo propio. Un torrent que no recibe datos
> termina con un error en vez de esperar para siempre, y `kget --remux` copia un archivo multimedia a otro formato sin
> recodificar.
> **Windows, instalado con el `.msi`:** cierra todo KGet abierto antes de actualizar desde la 1.10.0.
> **Si vienes de 1.9:** los secretos como `?token=...` se quitan de los enlaces que ya están en el historial, y no se
> puede deshacer. Para conservarlos, [desactiva la opción antes de actualizar](#secretos-en-los-enlaces). Ver el
> [CHANGELOG](CHANGELOG.es.md).

---

## Descargar KGet

| Sistema | Descarga | Cómo instalar |
|---------|----------|---------------|
| macOS 13+ (Apple Silicon) | [KGet para macOS (.dmg)](https://github.com/davimf721/KGet/releases/latest/download/KGet-macOS.dmg) | Ábrelo y arrastra KGet a Aplicaciones |
| Windows 10 / 11 (x64) | [Instalador de KGet (.msi)](https://github.com/davimf721/KGet/releases/latest/download/KGet-windows-x64.msi) | Ejecútalo; añade KGet al menú Inicio. No está firmado, así que SmartScreen puede preguntar: **Más información**, **Ejecutar de todas formas** |
| Windows, con Scoop | `scoop bucket add kget https://github.com/davimf721/scoop-kget` y después `scoop install kget` | Instala el comando `kget` y la app (menú Inicio, en Scoop Apps), sin permisos de administrador. No registra los enlaces `kget://` |
| Windows, con winget | `winget install davimf721.KGet` | **En revisión, todavía no disponible:** [winget-pkgs#509773](https://github.com/microsoft/winget-pkgs/pull/509773). Instala el `.msi` de arriba, con los enlaces `kget://` |
| Linux x86_64, cualquier distro | [AppImage de KGet](https://github.com/davimf721/KGet/releases/latest/download/KGet-x86_64.AppImage) | `chmod +x KGet-x86_64.AppImage` y ejecútalo |
| Debian, Ubuntu (x86_64) | [Paquete de KGet (.deb)](https://github.com/davimf721/KGet/releases/latest/download/kget_amd64.deb) | `sudo apt install ./kget_amd64.deb` |
| Solo línea de comandos | `brew install davimf721/kget/kget` o `cargo install Kget` | O un binario único para tu sistema en la [última release](https://github.com/davimf721/KGet/releases/latest) |

Los enlaces apuntan siempre a la última release. Los paquetes de Linux necesitan glibc 2.35 o posterior (Ubuntu 22.04,
Debian 12). Macs Intel: usa la línea de comandos (Homebrew). Checksums: `SHA256SUMS-<versión>.txt` en la [release](https://github.com/davimf721/KGet/releases/latest).
Para usar la app de escritorio sin instalarla, o un binario único de la línea de comandos, ver [Binarios precompilados](#binarios-precompilados).

---

## ¿Por qué KGet?

La mayoría de las herramientas de descarga son demasiado simples (clones de wget con una sola conexión) o demasiado pesadas (apps Electron). KGet es un **motor de descarga nativo en Rust** que ofrece:

- **Descargas turbo con múltiples conexiones** — divide archivos en rangos de bytes paralelos (hasta 32× más rápido en conexiones rápidas)
- **Cobertura completa de protocolos** — HTTP/HTTPS (HTTP/2), FTP/SFTP, WebDAV, magnet links, yt-dlp y modelos de IA de Hugging Face y Ollama en un solo binario
- **Varios frontends, un motor** — app macOS nativa en SwiftUI, GUI multiplataforma egui, interfaz de terminal, una CLI completa, una extensión de navegador y un servidor MCP para agentes de IA, todos con la misma cola de trabajos (opcionalmente en un daemon en segundo plano)
- **Una biblioteca Rust reutilizable** — incorpora el motor de descarga en tu app con una API builder fluida, errores tipados y canales de eventos

---

## Historial de descargas

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../docs/downloads/history-dark.svg">
  <img src="../docs/downloads/history-light.svg" width="100%" alt="Descargas de KGet desde marzo de 2025: total acumulado en crates.io de KGet y de KelpsGet, su nombre anterior, y descargas de cada release en GitHub">
</picture>

Ahora en crates.io: [![Descargas de KGet en crates.io](https://img.shields.io/crates/d/Kget?label=KGet&color=257de0)](https://crates.io/crates/Kget)
[![Descargas de KelpsGet en crates.io](https://img.shields.io/crates/d/kelpsget?label=KelpsGet&color=f47230)](https://crates.io/crates/kelpsget)

<details>
<summary>Qué se cuenta</summary>

- **Descargas, no personas:** una persona puede descargar varias veces, y los espejos y bots también cuentan.
- **crates.io:** KGet se llamaba KelpsGet hasta mayo de 2025, y cada nombre tiene su propia cuenta allí.
  [Mes a mes](../docs/downloads/crates-io.csv).
- **GitHub:** programas descargados de las [releases](https://github.com/davimf721/KGet/releases). GitHub guarda solo el
  total de cada archivo, así que no hay historial por fecha. Quedan fuera los checksums, los manifiestos de paquetes y,
  desde la 1.9.1, los archivos que descargan las pruebas del propio proyecto (la mayoría de los programas de Windows y
  Linux): GitHub cuenta juntas las pruebas y las personas.
  [Cada release, con la cuenta completa de GitHub](../docs/downloads/github-releases.csv).
- **No incluido:** Homebrew compila KGet desde el código fuente, que GitHub no cuenta. Scoop descarga los programas de
  Windows de arriba.

La imagen se actualiza cada semana.

</details>

---

## Características

### Protocolos de Descarga
| Protocolo | Flag | Notas |
|-----------|------|-------|
| HTTP / HTTPS | *(auto)* | Multi-conexión, reanudable, proxy HTTP/HTTPS/SOCKS5, archivos idénticos a los del servidor (sin descompresión) |
| FTP | `ftp://` *(auto)* o `--ftp` | Autenticado o anónimo, reanudable (`REST`) |
| SFTP | `sftp://` *(auto)* o `--sftp` | Contraseña o clave; verificación de host-key; reanudable |
| WebDAV | `--webdav` o `webdav://` | HTTP Basic auth en la URL |
| Magnet / BitTorrent | *(auto-detectado)* | Cliente torrent nativo (feature `torrent-native`) |
| Metalink `.meta4` / `.metalink` | *(auto)* o `--metalink` | Múltiples mirrors con fallback, SHA-256/512/MD5 verificado (RFC 5854) |
| Sitios de video | `--ytdlp` o *(auto-detectado)* | YouTube, Vimeo, Twitch, TikTok, Instagram… via yt-dlp |
| Streams HLS | *(auto-detectado)* | Listas `.m3u8` via yt-dlp; `--http` guarda el propio enlace |
| Hugging Face | `hf://` o `huggingface.co/…` *(auto)* | Modelos, datasets, spaces; `--include`/`--exclude`, `--revision`, `--hf-cache`; SHA-256 de LFS verificado |
| Ollama | `ollama://` *(auto)* | Descarga al directorio de modelos de Ollama (o archivos normales con `-O`); digests verificados |

### Motor de Descarga
- **Modo turbo** (`-a`) — conexiones paralelas por rangos de bytes en un motor asíncrono con work stealing, reanudable
- **HTTP/2 y HTTP/3** (`--http-version`) — HTTP/2 negociado automáticamente; HTTP/3 experimental tras una flag de compilación
- **Descarga en lote** (`--batch urls.txt`) — una URL por línea, `#` = comentario, `-j/--jobs N` descargas simultáneas (4 por defecto)
- **Programación** (`--at "HH:MM"`) — espera hasta la hora local especificada
- **Límite de velocidad** (`-l <bytes/s>`) — throttle global por token-bucket
- **Headers HTTP personalizados** (`-H "Nombre: Valor"`) — inyecta headers arbitrarios
- **Auto-extracción de archivos** (`--extract`) — descomprime después de la descarga (`.zip`, `.tar.gz`, `.7z`, …)
- **Verificación SHA-256** (`--sha256 <hash>`) — error si no coincide; nunca acepta archivos corruptos
- **Cualquier checksum** (`--checksum sha512:<hex>`) y **archivos sidecar** (`--checksum-url …/SHA256SUMS`) — formatos GNU, BSD y solo-hash
- **Content-Disposition** — usa nombres de archivo sugeridos por el servidor
- **Seguridad de nombres de archivo** — rechaza bytes nulos, path traversal, nombres reservados de Windows y nombres >255 bytes

### Integridad y Seguridad
- **Checksums multi-algoritmo** — SHA-256, SHA-512, SHA-1, MD5, BLAKE3
- **Verificación de host-key SFTP** — comprueba `~/.ssh/known_hosts`; error ante divergencia
- **Política de reintentos** — reintenta en 408/429/5xx y errores de red (respeta `Retry-After`); falla inmediata en los demás 4xx
- **Contraseñas guardadas** — contraseñas de FTP/SFTP/WebDAV/proxy y tokens de HF en el llavero del sistema (`--save-credentials`, `--credentials`); nunca en `config.json`
- **Eventos JSONL** (`--jsonl`) — eventos versionados (`"v":1`) legibles por máquina para todos los protocolos

### Historial y Persistencia
- **Historial de descargas** — cada descarga registrada en SQLite (`history.db`, `history.json` se migra); búsqueda
  con filtros, etiquetas y `--json`
- **Reglas inteligentes** — organiza en carpetas, añade etiquetas, omite o enlaza los duplicados
- **Daemon en segundo plano** — `kget daemon` + `kget queue …`: cola persistente que sobrevive a reinicios
- **REPL interactivo** (`--interactive`) — todas las opciones de descarga de la CLI, lotes, retry, checksums, autocompletado con Tab, historial persistente, Ctrl+C para pausar

### GUIs
- **App macOS nativa** — SwiftUI, sidebar `NavigationSplitView`, monitor de portapapeles, drag-and-drop de URLs, sparkline de velocidad, pestaña de historial, contenido de un ZIP antes de descargar, Share Extension, menú bar
- **GUI multiplataforma egui** (`kget-gui`, o `kget --gui`) — diseño inspirado en Apple, modo oscuro/claro adaptativo, navegación en sidebar, barra de progreso con shimmer
- **Interfaz de terminal** (`kget tui`) — cola, detalles e historial a pantalla completa en cualquier terminal
- **Extensión de navegador** — Chrome, Edge, Brave, Firefox: envía enlaces (o todas las descargas) a KGet

### Biblioteca
- **API builder fluida** — `kget::builder(url).connections(8).sha256("…").download()?`
- **Errores tipados** — enum `KgetError` con impls `From` para `reqwest::Error`, `io::Error`
- **Canal de eventos** — `.spawn()` retorna `(JoinHandle, Receiver<DownloadEvent>)`
- **API Async** — `.download_async()` / `.download_all_async()` con `--features async`
- **Descarga en memoria** — `.download_to_bytes()` y `.download_to_reader()`
- **Batch builder** — `kget::batch([…]).concurrency(4).download_all()`

---

## Instalación

### Homebrew (macOS / Linux)

```bash
brew install davimf721/kget/kget                           # solo CLI
brew install davimf721/kget/kget --with-gui                # con interfaz gráfica egui
brew install davimf721/kget/kget --with-torrent            # con cliente BitTorrent nativo
brew install davimf721/kget/kget --with-gui --with-torrent # todas las características opcionales
```

### Binarios precompilados

Descarga la última versión desde [Releases](https://github.com/davimf721/KGet/releases):
- **App para macOS** — `KGet-1.11.0-macOS-Native.dmg` (app SwiftUI nativa para Apple Silicon, sin necesidad de Rust)
- **Instalador para Windows** — `KGet-1.11.0-windows-x64.msi` (app de escritorio, acceso directo en el menú Inicio, `kget` en el PATH opcional)
- **Paquetes de Linux** — `KGet-1.11.0-x86_64.AppImage` (cualquier distro) y `kget_1.11.0_amd64.deb` (Debian, Ubuntu); los dos necesitan glibc 2.35 o posterior
- **App de escritorio sin instalar** — `kget-1.11.0-linux-x64-gui` / `.tar.gz` (Linux x86_64), `kget-1.11.0-windows-x64-gui.exe` / `.zip` (Windows x64)
- **CLI para macOS** — `kget-1.11.0-macos-arm64` (Apple Silicon) / `kget-1.11.0-macos-x64` (Intel)
- **CLI para Linux** — `kget-1.11.0-linux-x64`, `kget-1.11.0-linux-x64-static` (musl), `kget-1.11.0-linux-arm64`
- **CLI para Windows** — `kget-1.11.0-windows-x64.exe` / `.zip`
- Verifica con `SHA256SUMS-1.11.0.txt`

### Desde crates.io

```bash
cargo install Kget --features gui   # con GUI egui
cargo install Kget                  # solo CLI
```

### Desde código fuente

```bash
# Toolchain Rust: https://rustup.rs

# Dependencias Linux (Debian/Ubuntu)
sudo apt install -y libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
                    libxkbcommon-dev libssl-dev pkg-config

git clone https://github.com/davimf721/KGet.git
cd KGet
cargo build --release --features gui
./target/release/kget-gui        # o ./target/release/kget --gui
```

---

## Uso

### Descargas básicas

```bash
# HTTP/HTTPS
kget https://example.com/archivo.zip

# Guardar en ubicación específica
kget -O ~/Downloads/miarchivo.zip https://example.com/archivo.zip

# Modo turbo — conexiones paralelas, reanudable
kget -a https://releases.ubuntu.com/24.04/ubuntu-24.04-desktop-amd64.iso

# Modo silencioso
kget -q https://example.com/archivo.zip

# ¿Hay un KGet más nuevo? (la app consulta una vez al día; gui.check_updates lo desactiva)
kget --check-update

# Actualizar KGet de la forma en que se instaló (--check muestra lo que haría)
kget update
```

`kget update` averigua cómo se instaló KGet y lo actualiza de esa forma: Homebrew, Scoop y `cargo install` ejecutan su
propia actualización; winget se usa cuando tiene el paquete, si no el `.msi` se descarga y se abre; el `.deb` se instala
con `sudo apt-get`; un AppImage, la app de macOS (DMG para Apple Silicon) y un binario copiado a mano se reemplazan en su
lugar. Para un binario copiado a mano, KGet pregunta antes: `--yes` omite la pregunta y es necesario sin una terminal o
con `--jsonl`. Todo archivo descargado se comprueba antes con el `SHA256SUMS` de la versión. Una instalación del AUR
queda a cargo de tu helper del AUR, igual que todo lo que `kget update` no instaló (una compilación en `target/`, Nix, un
paquete rpm, una instalación global de Scoop, un `kget` dentro del AppImage o la app de otro programa): dice qué ejecutar
en su lugar. En Windows, el instalador o el gestor de paquetes se abre en su propia ventana y `kget` sale para que se
pueda reemplazar. La app de macOS también se actualiza sola: busca una versión nueva una vez al día (Settings > General
lo desactiva) o en KGet > Check for Updates..., y solo la descarga después de que haces clic en Update. La
[app de escritorio para Windows y Linux](DESKTOP.es.md#la-ventana-principal) hace lo mismo desde su barra de estado.
`cargo install` conserva las funciones (features de Cargo) con las que se instaló KGet.

**Windows, instalado con el `.msi` o winget:** KGet no se actualiza mientras otro `kget` o la app de la misma
instalación esté abierto, porque el instalador de Windows lo cerraría sin preguntar e interrumpiría los demás programas
de su terminal. Muestra qué cerrar, con los números de los procesos (PID), y termina con un error (`update_in_use` con
`--jsonl`). Detén el daemon con `kget daemon stop` (cierra antes el navegador si su extensión está descargando); la
app detiene e inicia su daemon sola. `winget upgrade` y un `.msi` que abres tú mismo no pasan por KGet y siguen cerrando
lo que esté abierto: cierra KGet antes.

### Protocolos

```bash
# FTP (anónimo o autenticado)
kget --ftp ftp://ftp.gnu.org/gnu/emacs/emacs-28.2.tar.gz
kget --ftp ftp://usuario:clave@servidor/archivo.zip

# SFTP (contraseña o clave)
kget --sftp sftp://usuario:clave@servidor/ruta/archivo.dat
kget --sftp sftp://usuario@servidor/ruta/archivo.dat

# WebDAV (auto-detectado por scheme)
kget webdav://archivos.miservidor.com/compartido/informe.pdf
kget webdavs://usuario:clave@nas.local/backups/db.tar.gz

# Magnet link (auto-detectado)
kget "magnet:?xt=urn:btih:HASH&dn=nombrearchivo"

# Metalink — prueba mirrors en orden de prioridad, verifica SHA-256
kget --metalink ubuntu-24.04.meta4
kget https://releases.ubuntu.com/ubuntu.meta4
```

### Modelos de IA (Hugging Face, Ollama)

```bash
kget hf://Qwen/Qwen2.5-0.5B-Instruct                          # repositorio completo en ./Qwen2.5-0.5B-Instruct/
kget hf://TheBloke/Llama-2-7B-GGUF --include "*Q4_K_M.gguf"    # solo los archivos que coinciden
kget hf://org/repo --revision v1.0 --exclude "*fp32*" -j 8     # tag/rama/commit, 8 archivos a la vez
kget hf://datasets/org/nombre/data/train.parquet               # un archivo de un dataset
kget hf://org/repo --hf-cache                                  # en ~/.cache/huggingface/hub para transformers
kget ollama://llama3.2:3b                                      # en ~/.ollama/models, listo para `ollama run`
kget ollama://llama3.2 -O ./modelos/                           # archivos normales
```

Los repositorios restringidos o privados usan `HF_TOKEN`, `HUGGING_FACE_HUB_TOKEN`, el token de `hf auth login` o
un token guardado con `kget --credentials add hf://token@huggingface.co`. Las descargas de modelos interrumpidas
omiten los archivos ya completos en la siguiente ejecución.

### Selección de archivos y seeding de torrents

```bash
kget --list-files "magnet:?xt=urn:btih:HASH"                   # lista numerada de archivos y sale
kget --select 1,3-5 "magnet:?xt=urn:btih:HASH"                 # solo estos archivos
kget --select-glob "*.mkv" ~/Downloads/serie.torrent           # solo las rutas que coinciden
kget --seed-ratio 1.5 --seed-time 2h "magnet:?xt=urn:btih:HASH"  # seguir compartiendo después
```

La selección, `--list-files` y `--seed-time` requieren el cliente nativo (`--features torrent-native`); el backend
Transmission admite `--select` y `--seed-ratio`. Con `--jsonl`, los eventos `torrent_stats` informan de peers,
seeders, velocidades, ratio y trackers.

En un enlace magnet, KGet pide la lista de archivos a los peers hasta cuatro veces y desiste tras 5 minutos sin
respuesta. Acepta peers en el primer puerto libre de 6881 a 6889 (después, en cualquiera libre), así que varios torrents
funcionan a la vez; un puerto definido en la configuración es el único usado. Ambas cosas son contribución de
[Zaick99](https://github.com/Zaick99).

Si un torrent no recibe nada durante 15 segundos, KGet dice por qué: ningún peer encontrado, ningún peer al alcance, o
conectado, pero esperando a que un peer envíe. Con `--jsonl`, el motivo es el campo `stall` de `torrent_stats`. Un peer
que pasa 1 minuto en silencio se desconecta y se prueba de nuevo más tarde. Cuando no llega nada de nadie, KGet también
puede rehacer todas las conexiones, pero solo si puede encontrar los peers sin el tracker (por la DHT o por el enlace
magnet), y nunca en un torrent privado. La mayoría de los torrents tiene trackers: esos se reinician una vez tras 90
segundos de silencio y, después, como máximo una vez cada 30 minutos, porque cada reinicio también avisa a los trackers.
Sin trackers, el reinicio llega tras 20 segundos si los peers estaban enviando, tras 1 minuto si nunca enviaron, y luego
cada vez con menos frecuencia. Un peer que solo descargaba de ti también se desconecta y tiene que volver.

Dos límites del cliente integrado vienen de su motor BitTorrent (librqbit); ambos los diagnosticó
[Zaick99](https://github.com/Zaick99). No tiene conexiones cifradas (MSE/PE), así que no puede usar peers que solo
aceptan esas, y una red que reconoce BitTorrent puede bloquearlo. Y cuando un peer deja de enviar mientras otros
siguen, las partes que se le pidieron pueden tardar en pedirse de nuevo, y la descarga puede ir más lenta que en otros
clientes. Transmission (`KGET_TORRENT_BACKEND=transmission`) tiene conexiones cifradas.

Con el cliente integrado, un archivo que no elegiste puede aparecer igual en la carpeta de la descarga, a veces con su
tamaño completo: las piezas de un torrent cruzan el límite entre archivos, así que la pieza que comparte con un archivo
elegido también se escribe en él. Solo esa pieza ocupa espacio en sistemas de archivos con archivos dispersos (APFS,
ext4, Btrfs, NTFS). En exFAT, FAT32 (muchas memorias USB y tarjetas de memoria) o HFS+ (discos externos antiguos de
Mac) el archivo ocupa su tamaño completo, así que elige una carpeta en otro sistema de archivos o reserva ese espacio.
Los archivos no elegidos se pueden borrar cuando terminan la descarga y el compartir: la pieza compartida hace falta
para sembrar o verificar el torrent de nuevo.

### Descargas de video

```bash
# Auto-detectado por el host de la URL
kget https://www.youtube.com/watch?v=dQw4w9WgXcQ

# Flag explícita con calidad
kget --ytdlp --quality 1080p https://vimeo.com/123456
kget --ytdlp --quality audio https://www.youtube.com/watch?v=dQw4w9WgXcQ

# Calidades: best, 1080p, 720p, 480p, 360p, audio

# Stream HLS (.m3u8); -O es una carpeta
kget -H "Authorization: Bearer TOKEN" -O videos https://example.com/live/index.m3u8

# Guardar el propio .m3u8, como una lista de canales de TV o radio
kget --http -O canales.m3u8 https://example.com/channels.m3u8
```

En los videos, `-O` es siempre una carpeta: `-O video.mp4` crea una carpeta con ese nombre. El nombre de un stream HLS
termina con un código corto hecho a partir de su enlace, porque muchos sitios llaman `index.m3u8` a todas sus listas.

yt-dlp usa el proxy de KGet y las cabeceras de `-H`. Envía esas cabeceras a todos los servidores que usa el video, excepto
`Cookie`. No están en la línea de comandos de yt-dlp, pero en un stream en vivo yt-dlp las pone en la de ffmpeg, que otros
programas del equipo pueden leer. Los streams en vivo solo funcionan sin proxy o con uno `http://`.

yt-dlp se busca en `PATH` y después en `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin` y `~/.local/bin` (así la
app de macOS encuentra el de Homebrew cuando se abre desde el Dock). En Windows, después de `PATH` se
busca en las carpetas de winget, Scoop, Chocolatey, pipx y `pip --user`. Define `KGET_YTDLP_PATH=/ruta/a/yt-dlp` para usar un
binario específico. ffmpeg, que yt-dlp necesita para unir el video y el audio de los mejores formatos, se busca en
`KGET_FFMPEG_PATH`, después en la carpeta de ese yt-dlp y después en los mismos lugares. Sin él, KGet descarga un formato
que ya viene en un solo archivo, que puede tener menor calidad. El daemon y las apps buscan ffmpeg una sola vez, así que
reinícialos después de instalarlo.

### Lote y programación

```bash
# Lote — una URL por línea, # = comentario
kget --batch urls.txt -O ~/Downloads/

# Patrones, solo con --glob: [01-10], [a-z], [1-9:2], {us,eu}; -O es un directorio
kget --glob "https://example.com/{us,eu}/part[01-20].zip" -O partes/

# Programar para las 23h de hoy (esta terminal espera hasta entonces)
kget --at "23:00" -a https://example.com/archivo-grande.iso

# El daemon guarda la programación y esta terminal la sigue (Ctrl+C deja de seguirla; el job sigue programado)
kget --via-daemon --at "23:00" -a https://example.com/archivo-grande.iso
```

### Checksums y verificación

```bash
# Verificar SHA-256 esperado
kget --sha256 abc123def456... https://example.com/archivo.iso

# Auto-extraer después de la descarga
kget --extract https://example.com/archivo.tar.gz

# Headers personalizados
kget -H "Authorization: Bearer token123" -H "Accept: application/json" https://api.ejemplo.com/exportar
```

### Búsqueda en el historial

```bash
kget --history                    # lista las últimas 50 descargas
kget --history --status failed --domain example.com --since 7d
kget --history --type video --sort largest --history-limit 10
kget --history --search ubuntu --tag linux --until 2026-10-01
kget --history --json             # array JSON (con --jsonl: un objeto por línea)
kget --history-clear              # elimina todas las entradas
kget --history-clear completed    # conserva solo los fallos
kget --history-clear failed       # elimina solo los fallos
```

Filtros: `--status` (completed, failed, cancelled, handed_off), `--domain` (incluye subdominios), `--type`
(video, audio, image, archive, document, disk, package o extensiones), `--protocol`, `--since`/`--until`
(`today`, `7d`, `12h`, `AAAA-MM-DD`; UTC), `--search`, `--tag`; `--sort newest|oldest|largest|smallest|name|fastest`,
`--history-limit`, `--history-offset`. El comando `history` del REPL acepta los mismos filtros.

### Reglas inteligentes, etiquetas y duplicados

```bash
kget --rules add name=ISOs ext=iso domain=ubuntu.com,debian.org folder="ISOs/{domain}" tags=linux
kget --rules add name=Avisar ext=iso 'run=/usr/local/bin/notify --file {path}'   # un comando después de cada descarga
kget --rules test https://releases.ubuntu.com/24.04/ubuntu.iso   # qué regla coincide y adónde iría
kget --rules enable                     # organiza todas las descargas (o --organize para una ejecución)
kget --rules enable builtins            # usa también las carpetas integradas Videos/Music/Images/…
kget --rules list                       # también: remove <nombre>, disable [nombre]
kget --rules suggest                    # reglas sugeridas a partir del historial (--ai consulta a Claude, --apply las añade)
kget --tag trabajo --tag q4 https://example.com/informe.pdf
kget --duplicates skip https://example.com/archivo.zip   # ¿ya descargado? skip | ask | download | link
kget --dedupe https://example.com/copia.iso              # ¿contenido idéntico ya guardado? enlace duro
```

Las reglas viven en `config.json` y se prueban en orden (gana la primera que coincida). Coinciden por dominio,
regex/glob de la URL, extensión, categoría, tipo MIME, tamaño o protocolo, y pueden fijar carpeta (`{category}`,
`{domain}`, `{ext}`, `{protocol}`, `{date:%Y-%m}`), etiquetas, conexiones, límite de velocidad, extracción o checksum
obligatorio. `-O` siempre gana a la carpeta de la regla. `--rules suggest --ai` requiere `ANTHROPIC_API_KEY` y envía
solo recuentos agregados, tras tu confirmación. Sin `--duplicates`, KGet pregunta en el terminal y vuelve a
descargar en los demás casos.

La acción `run` de una regla (`"run": ["programa", "arg", ...]` en `config.json`) ejecuta un comando cuando el archivo
ya está en su sitio, reemplazando `{path}`, `{name}`, `{url}` (sin usuario ni contraseña, y con `***` en los
[secretos](#secretos-en-los-enlaces)) y `{size}` en sus argumentos. Se ejecuta sin shell, sin stdin y con un tiempo
límite (`run_timeout`, 600 segundos por defecto), para un archivo que el trabajo guardó: no para una descarga fallida
ni para un archivo conservado por `--no-clobber`. Un código de salida distinto de cero es un aviso (y un evento
`rule_command` en `--jsonl`, y una línea en el registro del daemon); la descarga sigue siendo correcta. Solo
`config.json` define el comando: los trabajos enviados por el servidor MCP, la extensión del navegador o el daemon no
pueden. En Windows, un `.bat` o `.cmd` se ejecuta con `cmd.exe`; indica un `.exe` para evitarlo. El comando se ejecuta
en la carpeta del archivo. `{name}` viene del servidor y puede empezar por `-`, que un programa puede tomar por una
opción: prefiere `{path}`, que es absoluto.

### Contraseñas guardadas (llavero)

```bash
kget --save-credentials sftp://alice@servidor/backups/db.tar.gz   # pregunta una vez y guarda en el llavero
kget sftp://alice@servidor/backups/db.tar.gz                      # la próxima vez: sin preguntar
kget --credentials add ftp://bob@files.example.com                # guardar de antemano
kget --credentials list                                           # solo los destinos, nunca las contraseñas
kget --credentials delete ftp://bob@files.example.com
kget --credentials status                                         # qué llavero se usa
```

Las contraseñas van al Llavero de macOS, al Administrador de credenciales de Windows o a Secret Service (Linux/BSD).
Los destinos son `esquema://usuario@host[:puerto]` (sftp, ftp, webdav, webdavs o una URL de proxy),
`ssh-key:///ruta/a/la/clave` para la frase de la clave, o `hf://token@huggingface.co`. `--save-config` también guarda
ahí la contraseña del proxy. Define `KGET_KEYCHAIN=off` para desactivarlo.

### Secretos en los enlaces

Algunos enlaces llevan un secreto después del `?`: `?token=...`, `?key=...`, `?password=...`, `?X-Amz-Signature=...`.
Quien tiene el enlace puede descargar el archivo, así que KGet muestra y guarda `***` en lugar del secreto: en
mensajes, eventos `--jsonl`, registros, títulos, en el historial y en los comandos escritos en el modo interactivo. La
descarga en sí usa el enlace completo.

**Un enlace guardado sin su secreto no se puede volver a descargar desde el historial.** KGet lo dice (código de error
`link_secret_removed`) en vez de probar un enlace que no funciona: copia el enlace del sitio otra vez. Una descarga que
no terminó, o una que el daemon aún tiene en memoria, conserva el enlace completo y continúa como siempre. La cola del
daemon (`jobs.db`) y la lista de descargas sin terminar de la app (`gui-downloads.json`) lo guardan en disco hasta que
la descarga termina; solo tu usuario puede leer esos archivos.

**Actualizar desde KGet 1.9 o anterior limpia los enlaces ya guardados.** La primera vez que KGet 1.10 o posterior abre el
historial, quita los secretos de los enlaces antiguos en `history.db`, en lo que quedó de `history.json`
(`history.json.bak`, `history.json.corrupt`), en las descargas completadas y el registro del daemon, y en los comandos
escritos en el modo interactivo (`repl_history.txt`). **Las descargas que fallaron o se cancelaron también se
limpian**, si solo están en el historial: para intentarlo otra vez, copia el enlace del sitio. Solo lo que sigue en
una cola conserva su enlace. **Esto no se puede deshacer**, y no queda copia, porque la copia tendría los secretos.
KGet avisa una vez de cuántos enlaces limpió.

Para conservar los enlaces completos, desactiva la opción **antes de actualizar**. KGet 1.9 no tiene un comando para
ello:

1. Cierra KGet y detén el daemon (`kget daemon stop`).
2. Abre `config.json` (créalo si no existe) y pon `"privacy": {"hide_link_secrets": false}` en él:
   - macOS: `~/Library/Application Support/kget/config.json`
   - Linux: `~/.config/kget/config.json`
   - Windows: `%APPDATA%\kget\config.json`

   ```json
   {
     "privacy": {"hide_link_secrets": false}
   }
   ```

   Si el archivo ya tiene ajustes, añade solo la línea `"privacy"` dentro de las llaves de fuera, con una coma entre
   ella y el ajuste siguiente. Copia los nombres exactamente. Si KGet encuentra un nombre parecido, o este en otro
   lugar, no limpia nada hasta que lo corrijas, y `kget config privacy` te avisa.
3. Actualiza enseguida, sin volver a usar KGet 1.9: no conoce esta opción, y `--save-config` o el `config set` del modo
   interactivo escriben el archivo sin ella.

Con KGet 1.10 o posterior instalado:

```bash
kget config set privacy.hide_link_secrets false   # guarda los enlaces completos desde ahora
kget config set privacy.hide_link_secrets true    # vuelve a ocultarlos; limpia también los guardados entretanto
kget config privacy                               # la opción y cuántos enlaces antiguos se limpiaron
```

El usuario y la contraseña delante del host (`https://usuario:clave@host/`) nunca se muestran ni quedan en el
historial, con cualquier valor de la opción. El secreto se reconoce por el nombre del parámetro: uno que esté en la
ruta del enlace, o en un parámetro con un nombre poco común, no se oculta. Un enlace dentro de un parámetro también se
examina, pero no uno sin `/` o codificado dos veces. Un `key` que es un nombre de archivo (`key=pub/a.iso`) se
conserva. Un historial dañado que KGet apartó (`history.db.corrupt`) no se limpia.

### HTTP/2 y HTTP/3

```bash
kget -a https://example.com/grande.iso                       # auto: HTTP/2 vía ALPN si se ofrece, si no HTTP/1.1
kget -a --http-version 1.1 https://example.com/grande.iso    # nunca HTTP/2
kget -a --http-version 2 http://h2c.example.com/grande.iso   # HTTP/2 con conocimiento previo (también sin TLS)
```

Define un valor por defecto con `optimization.http_version` en `config.json`. `--http-version 3` (QUIC) es
experimental y requiere `RUSTFLAGS="--cfg reqwest_unstable" cargo build --release --features http3`; los demás
builds lo rechazan con un mensaje claro. Las descargas Metalink piden fragmentos a todos los mirrors a la vez y
descartan los que fallan.

### Daemon y cola

```bash
kget daemon                          # inicia el daemon en segundo plano (--foreground para quedarse en primer plano)
kget queue add -a https://example.com/grande.iso --wait   # encola una descarga y la sigue
kget queue add --glob "https://example.com/parte[01-20].zip"   # un job por URL del patrón
kget queue add https://example.com/grande.iso --at "03:00"   # empieza a las 03:00, incluso con la terminal cerrada
kget queue throttle on --limit 500K   # red medida: limita toda la cola (--pause la pausa; off vuelve a los perfiles)
kget queue when-done shutdown        # apaga el equipo cuando termine la cola (sleep, command "<cmd>", off, cancel; --always)
kget queue list                      # también: status <id>, pause, resume, cancel, rm, watch [ids]
kget https://example.com/archivo.zip --via-daemon         # cualquier descarga a través del daemon (Ctrl+C la deja en marcha)
kget daemon status                   # código de salida 3 si no está en marcha
kget daemon stop                     # los trabajos sin terminar continúan en el siguiente inicio
kget daemon reload                   # vuelve a leer config.json (reglas, ancho de banda); `kget --rules add/remove/...` ya lo hace
```

El daemon mantiene una cola persistente (`jobs.db`), ejecuta `daemon.max_concurrent` trabajos a la vez (`-j`) y
guarda en `daemon.download_dir` (por defecto `~/Downloads`); los clientes no pueden escribir fuera de él salvo que
`daemon.allow_outside_download_dir` esté activo. Escucha en un socket Unix `0600` (TCP de loopback con token en
Windows). Consulta [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md#daemon-and-mcp) para el protocolo y el modelo de
seguridad.

Un trabajo de la cola nunca escribe sobre un archivo que no le mandaron reemplazar, ni sobre uno que otro programa crea
mientras termina: la descarga recibe un nombre libre, como `archivo (1).iso`. En discos que no renombran en un solo
paso (exFAT y FAT32 en macOS) queda un caso: otro programa que escriba sobre el nombre final en el último instante
pierde su archivo.

### Uso desde agentes de IA (MCP)

```bash
claude mcp add kget -- kget mcp                           # Claude Code
claude mcp add kget -- kget mcp --root ~/Downloads/agente # limita el agente a una carpeta
```

`kget mcp` habla el Model Context Protocol por stdin/stdout. Herramientas: `download`, `download_status`,
`list_downloads`, `cancel_download`, `pause_download`, `resume_download`, `search_history`, `verify_checksum`,
`preview_zip`, `get_config`. Toda escritura (y todo archivo que leen `verify_checksum` o `preview_zip`) queda dentro de `--root` (por defecto, el
directorio de descargas del daemon). Usa el daemon en marcha, así que las descargas sobreviven a la sesión del
agente (`--start-daemon` inicia uno; `--no-daemon` lo mantiene todo en el propio proceso).

### App de escritorio (Linux y Windows)

`kget-gui` es una ventana para el mismo motor: añade enlaces pegándolos, arrastrándolos o copiándolos, prográmalos,
síguelos en tarjetas y consulta el historial, las reglas y la configuración. Inicia sesión en servidores FTP, SFTP,
WebDAV y HTTP (con el llavero del sistema), vuelve a listar las descargas sin terminar después de reiniciar y usa el
daemon cuando está en ejecución. Instálala con el `.msi` de Windows, el `.deb` o el AppImage de Linux, o los
ejecutables `-gui` simples del release. La [guía de la app de escritorio](DESKTOP.es.md) explica cada parte.

| Oscuro | Claro |
|---|---|
| ![La app de escritorio con descargas en curso, tema oscuro](../docs/images/desktop-main-dark.png) | ![La misma ventana en el tema claro](../docs/images/desktop-main-light.png) |

### Interfaz de terminal

```bash
kget tui            # usa el daemon si está en marcha; si no, descarga en este proceso
kget tui --daemon   # inicia/usa el daemon: las descargas continúan al salir
kget tui --local    # siempre en el propio proceso
```

Teclas: `a` añade una URL, `p`/Espacio pausa o reanuda, `c` cancela, `r` reintenta, `d` elimina, `o` abre,
`1`/`2` cola o historial, `/` busca en el historial, `f` filtra por estado, `?` ayuda, `q` sale. Incluida en los
builds por defecto (feature `tui`).

Un patrón como `https://example.com/f[01-10].zip` o `{a,b}.zip` (véase `--glob`) pide confirmación antes de añadir
todos los enlaces; `t` añade el texto como un solo enlace. `z` lista los archivos dentro del ZIP seleccionado sin
descargarlo, y Tab hace lo mismo con el enlace que se está escribiendo.

### Extensión de navegador

```bash
kget native-host install                    # registra en todos los navegadores instalados
kget native-host install --browser firefox  # o chrome, chromium, edge, brave
kget native-host uninstall
```

Después carga `browser-extension/` como extensión sin empaquetar (Chrome, Edge, Brave, Chromium) o como
complemento temporal (Firefox 128+). Añade "Download with KGet" al menú contextual, un popup con progreso en vivo y,
opcionalmente, interceptación de las descargas del navegador y detección de medios. Las descargas pasan por el daemon (que se inicia solo).
Consulta [browser-extension/README.md](../browser-extension/README.md).

### REPL Interactivo

```bash
kget --interactive
```

```
kget> https://example.com/archivo.zip       # pegar una URL la descarga
kget> cd ~/Downloads                        # carpeta donde esta sesión guarda los archivos
kget> set turbo on                          # valores de la sesión: turbo, quality, retries, timeout
kget> download -a -o "ubuntu.iso" --checksum-url https://host/SHA256SUMS https://releases.ubuntu.com/...
kget> download -l 1048576 -p socks5://127.0.0.1:1080 https://example.com/grande.iso   # solo esta descarga
kget> download --ytdlp --quality 720p https://youtube.com/watch?v=...
kget> batch urls.txt -j 8                   # descargas en paralelo desde un archivo
kget> info https://example.com/archivo.zip  # tamaño, tipo, ¿reanudable? (sin descargar)
kget> history failed                        # también: history 20 | completed | search <texto> | clear
kget> retry 2                               # repite una entrada; continúa el .part
kget> open last                             # también: reveal, extract, checksum, verify
kget> config set connections 8              # se guarda en config.json (config show | path | reset)
kget> doctor
kget> help download
```

Tab completa comandos, flags, claves de config y rutas; ↑/↓ recorren los comandos anteriores
(guardados entre sesiones). Ctrl+C detiene la descarga en curso y conserva los datos parciales — `retry last` la continúa.

### Eventos JSONL (para scripts y agentes)

```bash
kget --jsonl -a https://example.com/archivo.iso | jq -c 'select(.event=="progress") | .percent'
```

Cada línea es un objeto JSON con `"v": 1` y un campo `event` (`rule`, `started`, `progress`, `status`,
`files`, `file_progress`, `torrent_stats`, `phase`, `verified`, `duplicate`, `saved`, `completed`, `error`). El evento `phase` indica
verificación (`{"event":"phase","phase":"verifying","algorithm":"sha256"}`) o extracción
(`{"event":"phase","phase":"extracting"}`). Use los campos estructurados, nunca el texto de `status`.
Los nuevos eventos y campos no cambian `"v"`; ignore los que no conozca. Con `--via-daemon`, los eventos de la
descarga vienen del daemon con el mismo formato, y dos más identifican el job: `queued` (primera línea, con `job_id`
y `scheduled_at`) y `detached` (última línea cuando Ctrl+C suelta el job, con `job_id`, `state` y `scheduled_at`).
Vea el formato completo en el
[README en inglés](../README.md#jsonl-events-for-scripts-and-agents).

### Todas las flags CLI

Ejecuta `kget --help` para la lista completa.

| Flag | Descripción |
|------|-------------|
| `-a, --advanced` | Modo turbo — conexiones paralelas, reanudable |
| `--http-version <v>` | Versión HTTP del turbo: `auto` (HTTP/2 vía ALPN), `1.1`, `2`, `3` (requiere build `http3`); config: `optimization.http_version` |
| `-O, --output <ruta>` | Archivo o carpeta de salida |
| `-q, --quiet` | Salida mínima |
| `-c, --continue` | Continúa una descarga parcial (`<archivo>.part`) |
| `--no-clobber` | Omite la descarga si el archivo ya existe |
| `--retries <n>` | Intentos por petición (3 por defecto) |
| `--timeout <s>` | Timeout de conexión / por lectura (60 por defecto) |
| `-p, --proxy <url>` | Proxy HTTP, HTTPS o SOCKS5 |
| `--proxy-user`, `--proxy-pass` | Credenciales del proxy (la contraseña nunca se escribe en `config.json`) |
| `--proxy-type <t>` | `http`, `https`, `socks5` (se deduce de la URL del proxy si se omite) |
| `-l, --limit <bytes/s>` | Límite de velocidad en bytes por segundo (`0` = ilimitado) |
| `--save-config` | Guarda las flags de proxy/límite/torrent en `config.json` (contraseña del proxy → llavero) |
| `--save-credentials` | Guarda en el llavero las contraseñas que usa esta descarga |
| `--credentials <acción> [destino]` | `list`, `status`, `add <destino>`, `delete <destino>` |
| `-H, --header "Nombre: Valor"` | Header HTTP extra (repetible) |
| `--no-auto-referer` | No envía el origen de la URL como `Referer` en las descargas HTTP y en `--preview-zip`; config: `optimization.auto_referer` |
| `--sha256 <hash>` | Verificar SHA-256 después de la descarga |
| `--checksum <alg:hex>` | Verificar con sha256, sha512, sha1, md5 o blake3 |
| `--checksum-url <url>` | Verificar contra un archivo de checksums (GNU, BSD o solo hash) |
| `--extract` | Auto-extraer archivos después de la descarga |
| `--at "HH:MM"` | Programar descarga para hora local específica |
| `--batch <archivo\|->` | Descargar todas las URLs de un archivo (o stdin) |
| `--glob` | Expande `[01-10]`, `[a-z]`, `[1-9:2]`, `{us,eu}` en URLs http/https/ftp/sftp (como máximo 10000; `\[` es literal; `-O` pasa a ser un directorio) |
| `-j, --jobs <n>` | Descargas simultáneas en modo lote; archivos a la vez en `hf://`/`ollama://` (4 por defecto) |
| `--include`, `--exclude <glob>` | `hf://`: solo / omite los archivos que coinciden (repetible) |
| `--revision <rev>` | `hf://`: rama, tag o commit |
| `--hf-cache` | `hf://`: escribe en la caché del hub de Hugging Face |
| `-t, --torrent` | Fuerza torrent |
| `--list-files` | Torrent: lista numerada de archivos y sale (`torrent-native`) |
| `--remux <formato>` | Copia un archivo multimedia local a otro contenedor con ffmpeg, sin recodificar y conservando todas las pistas de vídeo, audio y subtítulos; las pistas de datos, como el timecode de las cámaras, quedan fuera (`-O` indica la salida y debe terminar en el mismo formato; `--no-clobber` conserva una existente). Una pista que el nuevo contenedor no admite hace fallar a ffmpeg: un MKV con subtítulos SRT no se convierte en MP4, y el error sugiere `mkv` |
| `--expand-url` | Muestra las URLs que representa un patrón de `--glob`, sin descargar (con `--jsonl`, un evento `url_list` que también trae la ruta de cada archivo). El usuario y la contraseña de la URL se muestran: no guarde la salida en registros |
| `--preview-zip` | Lista los archivos de un ZIP remoto o local sin descargarlo (requiere `Range` HTTP para archivos de más de 8 MiB; respeta `-H`, proxy y `--timeout`; con `--jsonl`, un evento `zip_preview`) |
| `--select <lista>`, `--select-glob <patrón>` | Torrent: descarga solo algunos archivos (repetible) |
| `--seed-ratio <r>`, `--seed-time <d>` | Torrent: sigue compartiendo hasta un ratio / durante un tiempo (`30m`, `2h`) |
| `--torrent-stall-timeout <d>` | Torrent: se rinde (error `torrent_stalled`, lo descargado se conserva) después de este tiempo sin recibir ningún dato (`30m`, `2h`; `0` espera para siempre). Por defecto: 10 minutos sin nada descargado, 60 con algún dato. `kget queue add` y `--via-daemon` también aceptan la opción, para ese job. `KGET_TORRENT_STALL_TIMEOUT=<duración>` vale para toda descarga, también en el servicio y las apps; en ambos, un número sin unidad son minutos. `"stall_timeout_secs"` (segundos) en la sección `torrent` de `config.json` hace lo mismo y queda guardado con la configuración. La opción va primero, luego la variable, luego la configuración |
| `--max-peers`, `--max-seeds`, `--torrent-port`, `--no-dht` | Ajustes del cliente torrent; `--max-peers` vale por torrent (por defecto: 128). `--save-config` guarda el valor en `peer_limit`, que gana a un `max_peers` editado a mano |
| `--organize`, `--no-organize` | Aplica (u omite) las reglas inteligentes en esta descarga |
| `--rules <acción> …` | `list`, `test <url>`, `add clave=valor…`, `remove <nombre>`, `enable\|disable [nombre\|builtins]`, `suggest` (`--ai`, `--apply`) |
| `--tag <etiqueta>` | Etiqueta guardada en el historial (repetible); con `--history`: filtra por etiqueta |
| `--duplicates <política>` | Ya descargado: `skip`, `ask`, `download`, `link` |
| `--dedupe` | Enlace duro al contenido idéntico que ya está en el historial |
| `--via-daemon` | Ejecuta la descarga a través del daemon en segundo plano (con `--glob`, un job por URL) |
| `--doctor` | Muestra diagnósticos y sale |
| `--check-update` | Indica si hay una versión nueva de KGet (consulta GitHub, 3 s como máximo; con `--jsonl`, un evento `update`) |
| `update [--check] [--yes]` | Actualiza KGet de la forma en que se instaló (Homebrew, Scoop, winget/.msi, cargo, .deb, AppImage, app de macOS o binario suelto), verificando el SHA256 de cada archivo; `--check` solo muestra los pasos; `--yes` reemplaza un binario suelto sin preguntar (obligatorio sin terminal o con `--jsonl`) |
| `--ftp`, `--sftp`, `--webdav` | Fuerza FTP / SFTP / WebDAV |
| `--ytdlp` | Enrutar por yt-dlp (auto-detectado para sitios de video y enlaces `.m3u8`) |
| `--http` | Descargar el propio enlace como archivo, sin yt-dlp (una lista de canales `.m3u8`, por ejemplo) |
| `--quality <q>` | Calidad yt-dlp: `best`, `1080p`, `720p`, `480p`, `360p`, `audio` |
| `--metalink` | Descargar desde manifiesto Metalink |
| `--history` | Mostrar historial (filtros: `--status`, `--domain`, `--type`, `--protocol`, `--since`, `--until`, `--search`, `--tag`, `--sort`, `--history-limit`, `--history-offset`, `--json`) |
| `--history-clear [completed\|failed]` | Limpiar historial |
| `--jsonl` | Emitir eventos JSON Lines a stdout |
| `--gui` | Abrir interfaz gráfica egui |
| `-i, --interactive` | Modo REPL interactivo |

| Subcomando | Descripción |
|------------|-------------|
| `kget daemon [--foreground] [status\|stop]` | Daemon de descargas en segundo plano |
| `kget config set CLAVE VALOR [--json]` | Guarda `daemon.download_dir`, `ytdlp_path`, `bandwidth.limit` (toda la cola), `optimization.auto_referer` o `privacy.hide_link_secrets` (`true` o `false`) en `config.json` y avisa al daemon en marcha |
| `kget config privacy [--seen CUANTOS] [--json]` | Si se ocultan los [secretos en los enlaces](#secretos-en-los-enlaces), y cuántos enlaces antiguos perdieron el suyo |
| `kget queue add\|list\|status\|cancel\|pause\|resume\|rm\|watch` | Gestiona la cola del daemon |
| `kget mcp [--root DIR]` | Servidor MCP para agentes de IA (stdio) |
| `kget tui [--daemon\|--local]` | Interfaz de terminal |
| `kget native-host install\|uninstall` | Registra el host nativo de la extensión de navegador |

---

## Uso como Biblioteca

KGet también es una biblioteca Rust reutilizable. Agrégala a tu proyecto:

```toml
[dependencies]
Kget = "1.11.0"
```

### API Builder (recomendada)

```rust
use kget::KgetError;

// Descarga simple
kget::builder("https://example.com/archivo.zip")
    .output("./downloads/")
    .connections(8)
    .sha256("abc123...")
    .download()?;

// Lote paralelo con canal de eventos
let results = kget::batch([
    "https://mirror1.example.com/archivo.iso",
    "https://mirror2.example.com/otro.tar.gz",
])
.concurrency(4)
.output_dir("./downloads/")
.download_all();

// Canal de eventos
let (handle, rx) = kget::builder("https://example.com/grande.iso")
    .connections(4)
    .spawn();

for event in rx {
    match event {
        kget::DownloadEvent::Progress { percent, .. } => print!("\r{:.1}%", percent),
        kget::DownloadEvent::Completed { path, .. } => println!("\nGuardado en {}", path),
        kget::DownloadEvent::Error(e) => eprintln!("Error: {}", e),
        _ => {}
    }
}
handle.join().ok();
```

Además del builder, la biblioteca expone la misma cola de trabajos que usan el daemon y las GUIs (`kget::JobManager`),
el despachador compartido (`kget::runner`), la búsqueda en el historial (`kget::queue::HistoryQuery`), el llavero
(`kget::credentials`), descargas de Hugging Face/Ollama (`kget::hf`, `kget::ollama`) y un cliente del daemon.
Consulta [LIB.es.md](LIB.es.md) y el [LIB.md en inglés](../LIB.md) (más actualizado) para la referencia completa.

---

## Build

```bash
# Solo CLI (sin GUI)
cargo build --release

# Con GUI egui (Linux/Windows/macOS)
cargo build --release --features gui

# Con cliente torrent nativo
cargo build --release --features torrent-native

# CLI mínima (sin llavero ni interfaz de terminal)
cargo build --release --no-default-features

# HTTP/3 experimental (QUIC)
RUSTFLAGS="--cfg reqwest_unstable" cargo build --release --features http3

# App macOS nativa + DMG (requiere Xcode)
./build-native-macos.sh
```

Los binarios de Linux y Windows se compilan en GitHub Actions; consulta [CONTRIBUTING](CONTRIBUTING.es.md#publicar-una-versión-mantenedores).

### Features

| Flag | Por defecto | Añade |
|------|-------------|-------|
| `keychain` | Sí | Contraseñas guardadas en el llavero del sistema (Rust puro) |
| `tui` | Sí | Interfaz de terminal `kget tui` (ratatui, Rust puro) |
| `gui` | | GUI egui, `torrent-native`, notificaciones |
| `torrent-native` | | Cliente BitTorrent integrado (librqbit): selección de archivos, seeding, estadísticas del swarm |
| `torrent-transmission` | | Cliente RPC de Transmission |
| `http3` | | HTTP/3 experimental; requiere `RUSTFLAGS="--cfg reqwest_unstable"` |
| `async` | | Helpers `download_async()` / `download_all_async()` del builder |

## Tests

```bash
cargo test
cargo test --lib --test unit_tests
cargo test --test mock_server_tests
cargo test --test robustness_tests  # disco lleno, cancelar a mitad de fragmento, archivo que cambia, Range ignorado
cargo test --test daemon_tests --test mcp_tests --test native_host_tests
cargo test -p kget-ffi              # pruebas del engine UniFFI
node --test browser-extension/tests/
cargo fuzz run url                  # fuzzing (cargo-fuzz, nightly; ver fuzz/)
./run-tests.sh
```

---

## Soporte de Plataformas

| Plataforma | CLI / TUI / daemon | GUI egui | App Nativa | Extensión de navegador |
|------------|--------------------|----------|------------|------------------------|
| macOS | Sí | Sí | SwiftUI DMG | Navegadores Chromium, Firefox |
| Linux | Sí | Sí | — | Navegadores Chromium, Firefox |
| Windows | Sí | Sí | — | Navegadores Chromium, Firefox |

---

## Links

- [Changelog](../CHANGELOG.md)
- [Referencia de Biblioteca (LIB.es.md)](LIB.es.md)
- [Arquitectura](../docs/ARCHITECTURE.md)
- [crates.io](https://crates.io/crates/Kget)
- [Contribuir](../CONTRIBUTING.md)
- [Política de privacidad (en inglés)](../PRIVACY.md)

## Comunidad

- [Dev.to](https://dev.to/davimf7221/kelpsget-v014-modern-download-manager-in-rust-4b9f)
- [r/rust](https://www.reddit.com/r/rust/comments/1kt69vh/after_5_months_of_development_i_finally_released/)
- [PitchHut](https://www.pitchhut.com/project/kelpsget)

## Colaboradores

Gracias a todas las personas que han contribuido a KGet, entre ellas [Zaick99](https://github.com/Zaick99),
[yehia2amer](https://github.com/yehia2amer) y [gladson](https://github.com/gladson). [CONTRIBUTORS.md](../CONTRIBUTORS.md) muestra qué aportó cada una.

## Licencia

MIT — ver [LICENSE](../LICENSE)
