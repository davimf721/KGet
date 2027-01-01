## Fixed
### en
- **`kget daemon stop` ends at once when the browser extension starts the daemon again.** It waited until no daemon
  was running, so it failed after 10 seconds although it had stopped the one it was asked to. It now ends without an
  error, and says when another daemon was started right after it and that it was probably the browser extension.
- **macOS and Linux: the app's update waits no more for a daemon that has already stopped.** When the browser extension
  had started the daemon, the update waited 15 seconds for it and then did not start it again, so unfinished downloads
  stayed stopped until something else did.

### pt-BR
- **O `kget daemon stop` termina na hora quando a extensão do navegador inicia o daemon de novo.** Ele esperava não
  haver daemon nenhum em execução e por isso falhava depois de 10 segundos, mesmo tendo parado o que devia. Agora
  termina sem erro, e avisa quando outro daemon foi iniciado em seguida e que provavelmente foi a extensão do
  navegador.
- **macOS e Linux: a atualização do app não espera mais por um daemon que já parou.** Quando a extensão do navegador
  tinha iniciado o daemon, a atualização esperava 15 segundos por ele e depois não o iniciava de novo, e os downloads
  inacabados ficavam parados até que outra coisa o iniciasse.

### es
- **`kget daemon stop` termina enseguida cuando la extensión del navegador inicia el daemon de nuevo.** Esperaba a
  que no hubiera ningún daemon en ejecución y por eso fallaba a los 10 segundos, aunque había detenido el que debía.
  Ahora termina sin error, y avisa cuando otro daemon se inició enseguida y que probablemente fue la extensión del
  navegador.
- **macOS y Linux: la actualización de la app ya no espera a un daemon que ya se detuvo.** Cuando la extensión del
  navegador había iniciado el daemon, la actualización lo esperaba 15 segundos y después no lo iniciaba de nuevo, y las
  descargas sin terminar quedaban detenidas hasta que otra cosa lo iniciara.
