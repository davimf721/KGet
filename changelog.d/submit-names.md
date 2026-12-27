## Fixed

### en
- **A download could replace the file of another one, in versions 1.8.0 to 1.9.3 too:** it happened in the background
  queue with two links that have the same file name: pause the first one, let the second finish, and resume the first,
  which was written over the file of the second. If you did this, check those files. Now a paused download keeps its
  name, two programs that add downloads at the same moment never get the same one, and a download never replaces a
  file that is not its own, unless it was asked to. In a queue saved by an older version, a download that finds a file
  with its name on the disk gets a new name.
- **An FTP or SFTP file could get data of another one, in versions 1.8.0 to 1.9.3 too:** when a download was cancelled
  or failed half way, and one with the same file name from another server was paused before it started and then
  resumed, it went on from the partial file of the first, and ended as completed with the wrong content. If you did
  this, download that file again. A download that wrote nothing yet now always starts from the beginning, and a
  cancelled or failed one keeps its name while its partial file is there.

### pt-BR
- **Um download podia substituir o arquivo de outro, também nas versões 1.8.0 a 1.9.3:** acontecia na fila em segundo
  plano, com dois links de mesmo nome de arquivo: pausar o primeiro, deixar o segundo terminar e retomar o primeiro,
  que era gravado por cima do arquivo do segundo. Se você fez isso, confira esses arquivos. Agora um download pausado
  guarda o seu nome, dois programas que adicionam downloads no mesmo instante nunca recebem o mesmo, e um download
  nunca substitui um arquivo que não é seu, a não ser que isso tenha sido pedido. Em uma fila salva por uma versão
  anterior, um download que encontra no disco um arquivo com o seu nome ganha outro nome.
- **Um arquivo de FTP ou SFTP podia receber dados de outro, também nas versões 1.8.0 a 1.9.3:** quando um download era
  cancelado ou falhava no meio, e outro de mesmo nome de arquivo e outro servidor era pausado antes de começar e
  depois retomado, ele continuava o arquivo parcial do primeiro e terminava como concluído, com o conteúdo errado. Se
  você fez isso, baixe esse arquivo de novo. Um download que ainda não gravou nada agora sempre começa do início, e um
  cancelado ou com falha guarda o seu nome enquanto o arquivo parcial existir.

### es
- **Una descarga podía reemplazar el archivo de otra, también en las versiones 1.8.0 a 1.9.3:** ocurría en la cola en
  segundo plano, con dos enlaces que tienen el mismo nombre de archivo: pausar la primera, dejar que la segunda
  termine y reanudar la primera, que se escribía sobre el archivo de la segunda. Si hiciste esto, revisa esos
  archivos. Ahora una descarga en pausa conserva su nombre, dos programas que añaden descargas a la vez nunca reciben
  el mismo, y una descarga nunca reemplaza un archivo que no es suyo, salvo que se haya pedido. En una cola guardada
  por una versión anterior, una descarga que encuentra en el disco un archivo con su nombre recibe otro nombre.
- **Un archivo de FTP o SFTP podía recibir datos de otro, también en las versiones 1.8.0 a 1.9.3:** cuando una
  descarga se cancelaba o fallaba a medias, y otra con el mismo nombre de archivo y otro servidor se pausaba antes de
  empezar y luego se reanudaba, seguía desde el archivo parcial de la primera y terminaba como completada, con el
  contenido equivocado. Si hiciste esto, descarga ese archivo de nuevo. Una descarga que aún no escribió nada ahora
  siempre empieza desde el principio, y una cancelada o fallida conserva su nombre mientras exista su archivo parcial.
