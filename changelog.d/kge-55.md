## Added

### en
- `kget-gui --doctor` prints the same diagnostics as `kget --doctor`.

### pt-BR
- `kget-gui --doctor` mostra o mesmo diagnóstico que `kget --doctor`.

### es
- `kget-gui --doctor` muestra el mismo diagnóstico que `kget --doctor`.

## Developer

### en
- CI opens the desktop app: on Linux under Xvfb in the Ubuntu 22.04 container, on Windows with Mesa's software
  OpenGL. It checks that the "KGet Downloader" window appears, that the app is still running 5 seconds later and
  that a second launch hands over to it, then closes it. `--version` and `--doctor` run first.

### pt-BR
- O CI abre o app de desktop: no Linux sob Xvfb no container Ubuntu 22.04, no Windows com o OpenGL por software do
  Mesa. Confere que a janela "KGet Downloader" aparece, que o app continua rodando 5 segundos depois e que uma
  segunda execução passa para ele, e então o fecha. Antes, roda `--version` e `--doctor`.

### es
- El CI abre la aplicación de escritorio: en Linux bajo Xvfb en el contenedor Ubuntu 22.04, en Windows con el OpenGL
  por software de Mesa. Comprueba que aparece la ventana "KGet Downloader", que la aplicación sigue en marcha 5
  segundos después y que una segunda ejecución pasa a ella, y luego la cierra. Antes ejecuta `--version` y `--doctor`.
