## Changed

### en
- **`kget update` tells you when the old daemon goes on:** the daemon that runs your queue keeps its version until it is
  restarted. If one is running after the update, or the browser extension may start the old one during the
  installation, the command says so and how to restart it: `kget daemon stop`. If it does not answer, you get its
  process number too.

### pt-BR
- **O `kget update` avisa quando o daemon antigo continua:** o daemon que cuida da fila mantém a versão dele até ser
  reiniciado. Se houver um rodando depois da atualização, ou se a extensão do navegador puder abrir o antigo durante a
  instalação, o comando avisa e diz como reiniciá-lo: `kget daemon stop`. Se ele não responder, o aviso traz também o
  número do processo.

### es
- **`kget update` avisa cuando el daemon antiguo sigue:** el daemon que lleva la cola mantiene su versión hasta que se
  reinicia. Si hay uno en marcha después de la actualización, o si la extensión del navegador puede abrir el antiguo
  durante la instalación, el comando lo avisa y dice cómo reiniciarlo: `kget daemon stop`. Si no responde, el aviso
  incluye también el número del proceso.

## Fixed

### en
- **After the app updated itself, an old daemon that does not stop no longer delays the app:** KGet asks it only once,
  opens the app, and tells you that the old version goes on. It also tells you if the old daemon always comes back.

### pt-BR
- **Depois que o app se atualiza, um daemon antigo que não para não atrasa mais o app:** o KGet pede só uma vez, abre o
  app e avisa que a versão antiga continua. Ele também avisa se o daemon antigo sempre volta.

### es
- **Después de que la aplicación se actualiza, un daemon antiguo que no se detiene ya no la retrasa:** KGet se lo pide
  una sola vez, abre la aplicación y avisa de que la versión antigua sigue. También avisa si el daemon antiguo vuelve
  siempre.
