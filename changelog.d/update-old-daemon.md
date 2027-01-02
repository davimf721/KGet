## Fixed

### en
- **After the app updated itself, downloads could go on in the old version:** with the browser extension in use, the old
  daemon could start again while the files were replaced, and stay until it was stopped. Now the app replaces it with
  the new one. If KGet cannot be sure that the daemon is its own, it does not stop it, and the app tells you.

### pt-BR
- **Depois que o app se atualizava, os downloads podiam continuar na versão antiga:** com a extensão do navegador em
  uso, o daemon antigo podia abrir de novo durante a troca dos arquivos e ficar até ser parado. Agora o app o troca
  pelo novo. Se o KGet não tem certeza de que o daemon é dele, não o para, e o app avisa.

### es
- **Después de que la aplicación se actualizaba, las descargas podían seguir en la versión antigua:** con la extensión
  del navegador en uso, el daemon antiguo podía iniciarse de nuevo mientras se cambiaban los archivos y quedarse hasta
  que se detuviera. Ahora la aplicación lo cambia por el nuevo. Si KGet no está seguro de que el daemon es suyo, no lo
  detiene, y la aplicación lo avisa.
