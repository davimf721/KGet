## Fixed

### en
- **A download could replace the file of another one, in versions 1.8.0 to 1.9.3 too:** it happened in the background
  queue with two links that have the same file name: pause the first one, let the second finish, and resume the first,
  which was written over the file of the second. If you did this, check those files. Now a paused download keeps its
  name, two programs that add downloads at the same moment never get the same one, and an HTTP, FTP, SFTP or WebDAV
  download leaves the file that is already there alone, unless it is its own or replacing it was asked for. In a queue
  saved by an older version, a download that finds a file with its name on the disk gets a new name. A rare case is
  left for 1.10.1: a file that another program creates with the same name almost at the instant KGet gives the
  download its final name is still replaced. So may be one written there after the download started, if the background
  service is killed while the download is still connecting.
- **With a smart rule that chooses the folder, a turbo, FTP or SFTP download could replace a file that was already
  there, in versions 1.8.0 to 1.9.3 too:** it happened in the background queue, with no pause or failure, when that
  folder had a file with the same name. With a wrong checksum, the old file could be deleted. If you use rules that
  choose the folder, check those files. Now the download gets a free name, such as `file (1).zip`, as a simple HTTP
  download already did. The same goes for a duplicate saved as a link, and for library users who ask for
  `OverwritePolicy::Rename`.
- **Two downloads with the same file name at the same time could mix their data, in versions 1.8.0 to 1.9.3 too:** it
  happened in the background queue, with a smart rule that chooses the folder and simple HTTP downloads: both wrote to
  one partial file, so one ended as completed with the wrong content and the other failed. If you did this, download
  those files again. Now the queue reserves the name before anything is written, also when the server gives it.
- **An FTP or SFTP file could get data of another one, in versions 1.8.0 to 1.9.3 too:** when a download was cancelled
  or failed half way, another one with the same file name, from another server, could go on from its partial file and
  end as completed with the wrong content. It happened if the second one was paused, or the background service
  restarted, before it started; with a smart rule that chooses the folder, it could happen with no pause at all. If
  this may have happened to you, compare the checksum of the file with the one the site publishes, or download it
  again. A download that wrote nothing yet now always starts from the beginning, and a cancelled or failed one keeps
  its name while its partial file is there.

### pt-BR
- **Um download podia substituir o arquivo de outro, também nas versões 1.8.0 a 1.9.3:** acontecia na fila em segundo
  plano, com dois links de mesmo nome de arquivo: pausar o primeiro, deixar o segundo terminar e retomar o primeiro,
  que era gravado por cima do arquivo do segundo. Se você fez isso, confira esses arquivos. Agora um download pausado
  guarda o seu nome, dois programas que adicionam downloads no mesmo instante nunca recebem o mesmo, e um download
  HTTP, FTP, SFTP ou WebDAV não mexe no arquivo que já está lá, a não ser que seja o seu ou que a substituição tenha
  sido pedida. Em uma fila salva por uma versão anterior, um download que encontra no disco um arquivo com o seu nome
  ganha outro nome. Um caso raro fica para a 1.10.1: um arquivo que outro programa cria com o mesmo nome quase no
  instante em que o KGet dá ao download o nome final ainda é substituído. Também pode ser substituído um arquivo
  gravado ali depois que o download começou, se o serviço em segundo plano for morto enquanto o download ainda está
  conectando.
- **Com uma regra inteligente que escolhe a pasta, um download turbo, FTP ou SFTP podia substituir um arquivo que já
  estava lá, também nas versões 1.8.0 a 1.9.3:** acontecia na fila em segundo plano, sem pausa nem falha, quando a
  pasta tinha um arquivo de mesmo nome. Com a soma de verificação errada, o arquivo antigo podia ser apagado. Se você
  usa regras que escolhem a pasta, confira esses arquivos. Agora o download ganha um nome livre, como `arquivo
  (1).zip`, como o download HTTP simples já fazia. O mesmo vale para um repetido salvo como link e para quem usa a
  biblioteca com `OverwritePolicy::Rename`.
- **Dois downloads de mesmo nome de arquivo ao mesmo tempo podiam misturar os dados, também nas versões 1.8.0 a
  1.9.3:** acontecia na fila em segundo plano, com uma regra inteligente que escolhe a pasta e downloads HTTP simples:
  os dois gravavam em um só arquivo parcial, então um terminava como concluído com o conteúdo errado e o outro
  falhava. Se você fez isso, baixe esses arquivos de novo. Agora a fila reserva o nome antes de gravar qualquer coisa,
  também quando é o servidor que o informa.
- **Um arquivo de FTP ou SFTP podia receber dados de outro, também nas versões 1.8.0 a 1.9.3:** quando um download era
  cancelado ou falhava no meio, outro de mesmo nome de arquivo, de outro servidor, podia continuar o arquivo parcial
  dele e terminar como concluído, com o conteúdo errado. Acontecia se o segundo fosse pausado, ou o serviço em segundo
  plano reiniciado, antes de ele começar; com uma regra inteligente que escolhe a pasta, podia acontecer sem pausa
  nenhuma. Se isso pode ter acontecido com você, compare a soma de verificação (checksum) do arquivo com a que o site
  publica, ou baixe-o de novo. Um download que ainda não gravou nada agora sempre começa do início, e um cancelado ou
  com falha guarda o seu nome enquanto o arquivo parcial existir.

### es
- **Una descarga podía reemplazar el archivo de otra, también en las versiones 1.8.0 a 1.9.3:** ocurría en la cola en
  segundo plano, con dos enlaces que tienen el mismo nombre de archivo: pausar la primera, dejar que la segunda
  termine y reanudar la primera, que se escribía sobre el archivo de la segunda. Si hiciste esto, revisa esos
  archivos. Ahora una descarga en pausa conserva su nombre, dos programas que añaden descargas a la vez nunca reciben
  el mismo, y una descarga HTTP, FTP, SFTP o WebDAV no toca el archivo que ya está allí, salvo que sea el suyo o que
  se haya pedido reemplazarlo. En una cola guardada por una versión anterior, una descarga que encuentra en el disco
  un archivo con su nombre recibe otro nombre. Queda un caso raro para la 1.10.1: un archivo que otro programa crea
  con el mismo nombre casi en el instante en que KGet da a la descarga su nombre final todavía se reemplaza. También
  puede reemplazarse uno escrito allí después de que la descarga empezara, si el servicio en segundo plano se mata
  mientras la descarga todavía se está conectando.
- **Con una regla inteligente que elige la carpeta, una descarga turbo, FTP o SFTP podía reemplazar un archivo que ya
  estaba allí, también en las versiones 1.8.0 a 1.9.3:** ocurría en la cola en segundo plano, sin pausa ni fallo,
  cuando la carpeta tenía un archivo con el mismo nombre. Con una suma de verificación incorrecta, el archivo antiguo
  podía borrarse. Si usas reglas que eligen la carpeta, revisa esos archivos. Ahora la descarga recibe un nombre
  libre, como `archivo (1).zip`, como ya hacía la descarga HTTP simple. Lo mismo vale para un duplicado guardado como
  enlace y para quien usa la biblioteca con `OverwritePolicy::Rename`.
- **Dos descargas con el mismo nombre de archivo a la vez podían mezclar sus datos, también en las versiones 1.8.0 a
  1.9.3:** ocurría en la cola en segundo plano, con una regla inteligente que elige la carpeta y descargas HTTP
  simples: las dos escribían en un solo archivo parcial, así que una terminaba como completada con el contenido
  equivocado y la otra fallaba. Si hiciste esto, descarga esos archivos de nuevo. Ahora la cola reserva el nombre
  antes de escribir nada, también cuando lo da el servidor.
- **Un archivo de FTP o SFTP podía recibir datos de otro, también en las versiones 1.8.0 a 1.9.3:** cuando una descarga
  se cancelaba o fallaba a medias, otra con el mismo nombre de archivo, de otro servidor, podía seguir desde su archivo
  parcial y terminar como completada, con el contenido equivocado. Ocurría si la segunda se pausaba, o el servicio en
  segundo plano se reiniciaba, antes de que empezara; con una regla inteligente que elige la carpeta, podía ocurrir sin
  ninguna pausa. Si esto pudo ocurrirte, compara la suma de verificación (checksum) del archivo con la que publica el
  sitio, o descárgalo de nuevo. Una descarga que aún no escribió nada ahora siempre empieza desde el principio, y una
  cancelada o fallida conserva su nombre mientras exista su archivo parcial.
