## Fixed

### en
- **A killed daemon no longer takes files of other programs for its own:** if `kget daemon` was killed while a download
  connected, and another program then put a file with that name in the folder, the restarted download replaced it, or
  continued a `.part` that was not its own. Now the daemon notes on the disk which file is the download's before it
  gets its name. A file of another program with the final name stays, and the download gets a free name. A `.part`
  that is not the download's is no longer continued: the download starts again, over it, as a new download does.
  One limit: on a FAT or exFAT disk on Linux, a `.part` is not known as the download's after the disk is mounted
  again (a power cut, for one), so that download starts again from zero.

### pt-BR
- **Um serviço morto não toma mais arquivos de outros programas como seus:** se o `kget daemon` fosse encerrado à força
  enquanto um download conectava, e outro programa pusesse um arquivo com aquele nome na pasta, o download retomado
  gravava por cima, ou continuava um `.part` que não era dele. Agora o serviço anota no disco qual arquivo é do download
  antes de ele ganhar o nome. Um arquivo de outro programa com o nome final fica, e o download ganha um nome livre. Um
  `.part` que não é do download não é mais continuado: o download recomeça, por cima dele, como faz um download novo.
  Um limite: em disco FAT ou exFAT no Linux, um `.part` não é reconhecido como do download depois que o disco é
  montado de novo (uma queda de energia, por exemplo), e esse download recomeça do zero.

### es
- **Un servicio terminado a la fuerza ya no toma archivos de otros programas como suyos:** si `kget daemon` se cerraba a
  la fuerza mientras una descarga conectaba, y otro programa ponía un archivo con ese nombre en la carpeta, la descarga
  reanudada lo reemplazaba, o continuaba un `.part` que no era suyo. Ahora el servicio anota en el disco qué archivo es
  de la descarga antes de darle el nombre. Un archivo de otro programa con el nombre final se conserva y la descarga
  recibe un nombre libre. Un `.part` que no es de la descarga ya no se continúa: la descarga empieza de nuevo, sobre
  él, como lo hace una descarga nueva. Un límite: en un disco FAT o exFAT en Linux, un `.part` no se reconoce como de
  la descarga después de montar el disco otra vez (un corte de luz, por ejemplo), y esa descarga empieza desde cero.
