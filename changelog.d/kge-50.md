## Added

### en
- **Desktop app for Linux and Windows in every release:** `kget-<version>-linux-x64-gui` (with a `.tar.gz`) and
  `kget-<version>-windows-x64-gui.exe` (with a `.zip`). It is a separate `kget-gui` executable, so the CLI downloads
  stay the same size. On Windows it opens without a console window. The Linux build runs on Ubuntu 22.04, Debian 12
  or newer (x86_64, X11 or Wayland); its folder picker uses xdg-desktop-portal (or `zenity`), and its error dialogs need
  `zenity`.
- `kget-gui <url>` opens with the URL already filled in, which also covers dropping a file on the app. Startup errors,
  including a bad argument, appear in a dialog.
- Building with `--features gui` now also produces `kget-gui`; `kget --gui` keeps working.

### pt-BR
- **App de desktop para Linux e Windows em todo release:** `kget-<versão>-linux-x64-gui` (com um `.tar.gz`) e
  `kget-<versão>-windows-x64-gui.exe` (com um `.zip`). É um executável separado, `kget-gui`, então os downloads da CLI
  continuam do mesmo tamanho. No Windows ele abre sem janela de console. A versão de Linux roda no Ubuntu 22.04,
  Debian 12 ou mais novos (x86_64, X11 ou Wayland); o seletor de pastas usa o xdg-desktop-portal (ou o `zenity`), e as
  caixas de erro precisam do `zenity`.
- `kget-gui <url>` abre com a URL já preenchida, o que também vale para soltar um arquivo sobre o app. Erros na
  abertura, inclusive um argumento inválido, aparecem numa caixa de diálogo.
- Compilar com `--features gui` agora também gera o `kget-gui`; `kget --gui` continua funcionando.

### es
- **App de escritorio para Linux y Windows en cada versión:** `kget-<versión>-linux-x64-gui` (con un `.tar.gz`) y
  `kget-<versión>-windows-x64-gui.exe` (con un `.zip`). Es un ejecutable aparte, `kget-gui`, así que las descargas de
  la CLI mantienen su tamaño. En Windows se abre sin ventana de consola. La versión de Linux funciona en Ubuntu 22.04,
  Debian 12 o más recientes (x86_64, X11 o Wayland); el selector de carpetas usa xdg-desktop-portal (o `zenity`), y los
  cuadros de error necesitan `zenity`.
- `kget-gui <url>` se abre con la URL ya escrita, lo que también sirve al soltar un archivo sobre la app. Los errores
  al abrir, incluido un argumento inválido, aparecen en un cuadro de diálogo.
- Compilar con `--features gui` ahora también genera `kget-gui`; `kget --gui` sigue funcionando.

## Developer

### en
- CI builds `kget-gui` on Linux and Windows and checks that it reports its version.

### pt-BR
- O CI compila o `kget-gui` no Linux e no Windows e confere se ele informa a versão.

### es
- El CI compila `kget-gui` en Linux y Windows y comprueba que informa su versión.
