## Fixed

### en
- **A server that ignores `Range` could replace a partial download by a smaller piece:** resuming against a server
  that answers every request with the first bytes of the file as `bytes 0-N/*` started over, wrote that piece over
  a larger `.part` and saved it as the whole file. The download now fails and the `.part` stays as it was.
- **"The server did not confirm the end" in `--jsonl` and in the apps:** when a server that names no size answers
  the request after the last bytes with an error, the `error` event now has the code `end_not_confirmed` and the
  whole explanation in its message. It had the code of the status (`http_403`), and the explanation was a line that
  `--jsonl` and `--quiet` do not print. The partial download is kept, as before.
- **A link that works only once, on a server that names no size:** the request that would confirm the end is
  refused, so the download still fails with `end_not_confirmed` and the `.part` kept. The message now says that
  the `.part` may be the whole file, and to compare its size or checksum with the ones of the source before
  renaming it. KGet does not take it for complete by itself.

### pt-BR
- **Um servidor que ignora `Range` podia trocar um download parcial por um pedaço menor:** a retomada contra um
  servidor que responde a todo pedido com os primeiros bytes do arquivo como `bytes 0-N/*` recomeçava, gravava esse
  pedaço sobre um `.part` maior e o salvava como o arquivo inteiro. Agora o download falha e o `.part` fica como
  estava.
- **"O servidor não confirmou o fim" no `--jsonl` e nos apps:** quando um servidor que não informa o tamanho
  responde com erro ao pedido depois dos últimos bytes, o evento `error` agora tem o código `end_not_confirmed` e a
  explicação inteira na mensagem. Tinha o código do status (`http_403`), e a explicação era uma linha que `--jsonl`
  e `--quiet` não imprimem. O download parcial é mantido, como antes.
- **Link que só funciona uma vez, em servidor que não informa o tamanho:** o pedido que confirmaria o fim é
  recusado, então o download continua falhando com `end_not_confirmed` e o `.part` mantido. A mensagem agora diz
  que o `.part` pode ser o arquivo inteiro, e para comparar o tamanho ou a soma com os da origem antes de
  renomear. O KGet não o dá por completo sozinho.

### es
- **Un servidor que ignora `Range` podía cambiar una descarga parcial por un trozo menor:** la reanudación contra un
  servidor que responde a toda petición con los primeros bytes del archivo como `bytes 0-N/*` empezaba de nuevo,
  escribía ese trozo sobre un `.part` mayor y lo guardaba como el archivo entero. Ahora la descarga falla y el
  `.part` queda como estaba.
- **"El servidor no confirmó el final" en `--jsonl` y en las apps:** cuando un servidor que no indica el tamaño
  responde con un error a la petición posterior a los últimos bytes, el evento `error` ahora tiene el código
  `end_not_confirmed` y la explicación entera en su mensaje. Tenía el código del estado (`http_403`), y la
  explicación era una línea que `--jsonl` y `--quiet` no imprimen. La descarga parcial se conserva, como antes.
- **Enlace que solo funciona una vez, en un servidor que no indica el tamaño:** la petición que confirmaría el
  final se rechaza, así que la descarga sigue fallando con `end_not_confirmed` y el `.part` conservado. El mensaje
  ahora dice que el `.part` puede ser el archivo entero, y que se compare su tamaño o su suma con los del origen
  antes de renombrarlo. KGet no lo da por completo por sí mismo.
