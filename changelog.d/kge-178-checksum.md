## Fixed

### en
- **A file of another program is no longer deleted by a wrong checksum:** with `--checksum`, `--checksum-url`, and
  `--sha256` in FTP and SFTP, the file already had its final name while it was checked. If another program put its own
  file there in the meantime and the checksum was wrong, KGet deleted that file. Now the download is checked while it
  is still a `.part` file and only gets its name if the checksum is right. A file it was to replace is not touched
  until then.

### pt-BR
- **Um checksum errado não apaga mais o arquivo de outro programa:** com `--checksum`, `--checksum-url`, e `--sha256` em
  FTP e SFTP, o arquivo já tinha o nome final enquanto era conferido. Se outro programa pusesse um arquivo próprio ali
  nesse meio-tempo e o checksum estivesse errado, o KGet apagava esse arquivo. Agora o download é conferido enquanto
  ainda é um arquivo `.part` e só ganha o nome se o checksum estiver certo. Um arquivo que ele substituiria fica
  intacto até lá.

### es
- **Un checksum incorrecto ya no borra el archivo de otro programa:** con `--checksum`, `--checksum-url`, y `--sha256`
  en FTP y SFTP, el archivo ya tenía su nombre final mientras se comprobaba. Si otro programa ponía allí un archivo
  propio mientras tanto y el checksum era incorrecto, KGet borraba ese archivo. Ahora la descarga se comprueba mientras
  todavía es un archivo `.part` y solo recibe el nombre si el checksum es correcto. Un archivo que iba a reemplazar
  queda intacto hasta entonces.
