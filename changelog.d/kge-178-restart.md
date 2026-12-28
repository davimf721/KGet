## Fixed

### en
- **A killed daemon no longer takes files of other programs for its own:** if `kget daemon` was killed while a download
  connected, and another program then put a file with that name in the folder, the restarted download replaced it, or
  continued a `.part` that was not its own. Now the daemon notes on the disk which file is the download's before it
  gets its name. Any other file stays, and the download gets a free name.

### pt-BR
- **Um serviço morto não toma mais arquivos de outros programas como seus:** se o `kget daemon` fosse encerrado à força
  enquanto um download conectava, e outro programa pusesse um arquivo com aquele nome na pasta, o download retomado
  gravava por cima, ou continuava um `.part` que não era dele. Agora o serviço anota no disco qual arquivo é do download
  antes de ele ganhar o nome. Qualquer outro arquivo fica, e o download ganha um nome livre.

### es
- **Un servicio terminado a la fuerza ya no toma archivos de otros programas como suyos:** si `kget daemon` se cerraba a
  la fuerza mientras una descarga conectaba, y otro programa ponía un archivo con ese nombre en la carpeta, la descarga
  reanudada lo reemplazaba, o continuaba un `.part` que no era suyo. Ahora el servicio anota en el disco qué archivo es
  de la descarga antes de darle el nombre. Cualquier otro archivo se conserva y la descarga recibe un nombre libre.

## Developer

### en
- `JobInfo` has a new public field, `partial` (`Option<String>`), also in the JSON of the daemon. Code that builds a
  `JobInfo` with every field needs to add it. Jobs saved by older versions load as before.

### pt-BR
- `JobInfo` tem um campo público novo, `partial` (`Option<String>`), também no JSON do serviço. Código que monta um
  `JobInfo` com todos os campos precisa acrescentá-lo. Jobs salvos por versões antigas abrem como antes.

### es
- `JobInfo` tiene un campo público nuevo, `partial` (`Option<String>`), también en el JSON del servicio. El código que
  construye un `JobInfo` con todos los campos debe añadirlo. Los trabajos guardados por versiones antiguas se abren como
  antes.
