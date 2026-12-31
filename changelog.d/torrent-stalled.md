## Changed

### en
- **A torrent with no data no longer waits forever:** a torrent that got nothing for 10 minutes, or that stopped
  midway for 60 minutes, now ends with the error `torrent_stalled`, which says so and can be tried again. What was
  downloaded is kept, and trying again continues from there. `--torrent-stall-timeout <duration>` changes the time
  (`0` waits forever, as before); `KGET_TORRENT_STALL_TIMEOUT=<duration>` does it for every download, also in the
  daemon and the apps. In both, a number without a unit is minutes.
- `kget queue list` shows, under a running torrent, why it gets nothing and for how long, as the apps do.

### pt-BR
- **Um torrent sem dados não espera mais para sempre:** um torrent que não recebeu nada por 10 minutos, ou que parou
  no meio por 60 minutos, agora termina com o erro `torrent_stalled`, que diz isso e permite tentar de novo. O que foi
  baixado fica, e tentar de novo continua dali. `--torrent-stall-timeout <duração>` muda o tempo (`0` espera para
  sempre, como antes); `KGET_TORRENT_STALL_TIMEOUT=<duração>` faz isso para todo download, também no serviço e nos
  apps. Nos dois, número sem unidade vale minutos.
- `kget queue list` mostra, embaixo de um torrent em andamento, por que ele não recebe nada e há quanto tempo, como
  os apps já fazem.

### es
- **Un torrent sin datos ya no espera para siempre:** un torrent que no recibió nada durante 10 minutos, o que se
  detuvo a la mitad durante 60 minutos, ahora termina con el error `torrent_stalled`, que lo dice y permite
  reintentar. Lo descargado se conserva, y reintentar continúa desde ahí. `--torrent-stall-timeout <duración>` cambia
  el tiempo (`0` espera para siempre, como antes); `KGET_TORRENT_STALL_TIMEOUT=<duración>` lo hace para toda descarga,
  también en el servicio y las apps. En ambos, un número sin unidad son minutos.
- `kget queue list` muestra, debajo de un torrent en curso, por qué no recibe nada y desde hace cuánto, como ya lo
  hacen las apps.
