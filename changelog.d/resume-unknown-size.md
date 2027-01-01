## Fixed

### en
- **A resumed download could end as complete with part of the file missing:** with a server that does not say the
  size of the file when it answers a resume, and that sends less than what was asked for, `kget -c` took the end of
  that answer for the end of the file. It now asks for the rest, piece by piece, until the server says there is no
  more. A server that sends a file of known size in pieces no longer runs out of attempts either. If such a server
  refuses that last request (a link that works once, for example), the download ends with its error and the
  `.part` is kept: an error is not taken for the end of the file.

### pt-BR
- **Um download retomado podia terminar como completo faltando parte do arquivo:** com um servidor que não informa o
  tamanho do arquivo ao responder uma retomada, e que envia menos do que foi pedido, o `kget -c` tomava o fim dessa
  resposta pelo fim do arquivo. Agora ele pede o resto, pedaço por pedaço, até o servidor dizer que não há mais. Um
  servidor que envia em pedaços um arquivo de tamanho conhecido também não esgota mais as tentativas. Se um servidor
  assim recusa esse último pedido (um link que só funciona uma vez, por exemplo), o download termina com o erro dele
  e o `.part` fica guardado: um erro não é tomado pelo fim do arquivo.

### es
- **Una descarga reanudada podía terminar como completa con parte del archivo faltando:** con un servidor que no
  informa el tamaño del archivo al responder una reanudación, y que envía menos de lo pedido, `kget -c` tomaba el
  final de esa respuesta por el final del archivo. Ahora pide el resto, trozo a trozo, hasta que el servidor dice
  que no hay más. Un servidor que envía en trozos un archivo de tamaño conocido tampoco agota ya los intentos. Si un
  servidor así rechaza esa última petición (un enlace de un solo uso, por ejemplo), la descarga termina con su error
  y el `.part` se conserva: un error no se toma por el final del archivo.
