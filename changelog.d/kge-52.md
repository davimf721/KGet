## Added

### en
- **Linux packages in every release:** `KGet-<version>-x86_64.AppImage` runs on any x86_64 distribution with glibc
  2.35 or newer (`chmod +x` and open it), and `kget_<version>_amd64.deb` installs `kget` and `kget-gui` on Debian 12,
  Ubuntu 22.04 and newer, with an app menu entry, the KGet icon and `kget://` links. The `.deb` declares the libraries
  the app loads (X11, Wayland, xkbcommon, OpenGL) and recommends `zenity`.

### pt-BR
- **Pacotes de Linux em todo release:** `KGet-<versão>-x86_64.AppImage` roda em qualquer distribuição x86_64 com glibc
  2.35 ou mais nova (basta `chmod +x` e abrir), e `kget_<versão>_amd64.deb` instala o `kget` e o `kget-gui` no
  Debian 12, Ubuntu 22.04 e mais novos, com entrada no menu de apps, o ícone do KGet e os links `kget://`. O `.deb`
  declara as bibliotecas que o app carrega (X11, Wayland, xkbcommon, OpenGL) e recomenda o `zenity`.

### es
- **Paquetes de Linux en cada versión:** `KGet-<versión>-x86_64.AppImage` funciona en cualquier distribución x86_64 con
  glibc 2.35 o más reciente (basta `chmod +x` y abrirlo), y `kget_<versión>_amd64.deb` instala `kget` y `kget-gui` en
  Debian 12, Ubuntu 22.04 y más recientes, con entrada en el menú de aplicaciones, el icono de KGet y los enlaces
  `kget://`. El `.deb` declara las bibliotecas que carga la app (X11, Wayland, xkbcommon, OpenGL) y recomienda `zenity`.

## Changed

### en
- The `kget-<version>-linux-x64` CLI is now built on Ubuntu 22.04 (glibc 2.35), like the desktop app, so it also runs
  on Ubuntu 22.04 and Debian 12.

### pt-BR
- A CLI `kget-<versão>-linux-x64` agora é compilada no Ubuntu 22.04 (glibc 2.35), como o app de desktop, e por isso
  também roda no Ubuntu 22.04 e no Debian 12.

### es
- La CLI `kget-<versión>-linux-x64` ahora se compila en Ubuntu 22.04 (glibc 2.35), como la app de escritorio, así que
  también funciona en Ubuntu 22.04 y Debian 12.

## Developer

### en
- CI builds the `.deb` and the AppImage, installs the `.deb` on a clean Ubuntu 22.04 (files, `desktop-file-validate`,
  the `kget://` handler, both programs' `--version`, removal) and runs the extracted AppImage. The release runs the
  same check before publishing.

### pt-BR
- O CI gera o `.deb` e o AppImage, instala o `.deb` num Ubuntu 22.04 limpo (arquivos, `desktop-file-validate`, o
  tratador de `kget://`, o `--version` dos dois programas, remoção) e roda o AppImage extraído. A release faz a mesma
  checagem antes de publicar.

### es
- El CI genera el `.deb` y el AppImage, instala el `.deb` en un Ubuntu 22.04 limpio (archivos, `desktop-file-validate`,
  el manejador de `kget://`, el `--version` de los dos programas, desinstalación) y ejecuta el AppImage extraído. La
  release hace la misma comprobación antes de publicar.
