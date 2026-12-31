## Changed

### en
- **Updating the Windows `.msi` installation asks you to close KGet first:** `kget update` and the app's **Update**
  button no longer start the installer while another `kget` or `kget-gui` of the same installation is open. The
  installer closed it without asking, and stopped the other programs of its terminal as a Ctrl+C does. Now KGet lists
  what to close, with the process IDs, and ends with an error (`update_in_use` with `--jsonl`). The daemon counts: stop
  it with `kget daemon stop` (the app stops its daemon itself). The browser extension does not: it starts KGet again.
  `winget upgrade` and a `.msi` that you open yourself do not go through KGet and still close whatever is open.

### pt-BR
- **Atualizar a instalação pelo `.msi` do Windows pede para fechar o KGet antes:** o `kget update` e o botão **Update**
  do app não abrem mais o instalador enquanto outro `kget` ou `kget-gui` da mesma instalação estiver aberto. O
  instalador o fechava sem perguntar e parava os outros programas do terminal dele, como um Ctrl+C. Agora o KGet lista
  o que fechar, com os números dos processos (PID), e termina com erro (`update_in_use` com `--jsonl`). O daemon conta:
  pare-o com `kget daemon stop` (o app para o próprio daemon sozinho). A extensão do navegador não conta: ela inicia o
  KGet de novo. O `winget upgrade` e um `.msi` que você mesmo abre não passam pelo KGet e continuam fechando o que
  estiver aberto.

### es
- **Actualizar la instalación con el `.msi` de Windows pide cerrar KGet antes:** `kget update` y el botón **Update** de
  la app ya no abren el instalador mientras otro `kget` o `kget-gui` de la misma instalación esté abierto. El instalador
  lo cerraba sin preguntar y detenía los demás programas de su terminal, como un Ctrl+C. Ahora KGet muestra qué cerrar,
  con los números de los procesos (PID), y termina con un error (`update_in_use` con `--jsonl`). El daemon cuenta:
  detenlo con `kget daemon stop` (la app detiene su propio daemon). La extensión del navegador no cuenta: vuelve a
  iniciar KGet. `winget upgrade` y un `.msi` que abres tú mismo no pasan por KGet y siguen cerrando lo que esté abierto.
