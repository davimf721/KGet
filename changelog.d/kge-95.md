## Fixed

### en
- On Windows, opening a file, folder or link (the REPL `open` command, the desktop app, magnet links without a torrent
  backend, the Transmission web page) now uses the Windows shell API directly instead of `cmd.exe`, so file names with
  characters such as `&`, `^` or `%` open correctly.

### pt-BR
- No Windows, abrir um arquivo, pasta ou link (o comando `open` do REPL, o app de desktop, links magnet sem backend de
  torrent, a página web do Transmission) agora usa diretamente a API do shell do Windows em vez do `cmd.exe`, então
  nomes de arquivo com caracteres como `&`, `^` ou `%` abrem corretamente.

### es
- En Windows, abrir un archivo, carpeta o enlace (el comando `open` del REPL, la app de escritorio, enlaces magnet sin
  backend de torrent, la página web de Transmission) ahora usa directamente la API del shell de Windows en lugar de
  `cmd.exe`, así que los nombres de archivo con caracteres como `&`, `^` o `%` se abren correctamente.
