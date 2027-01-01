## Fixed

### en
- **Windows `.msi`: an update no longer stops because of a daemon that has just started.** When the browser extension
  started the daemon again in the middle of an update, KGet could take it for another open `kget` and refuse once, with
  `update_in_use`. It now gives a `kget` that has just been opened up to 10 seconds to show what it is. `kget update`
  still asks you to stop a running daemon, and now says so for one that has just started too.

### pt-BR
- **`.msi` do Windows: a atualização não para mais por causa de um daemon que acabou de iniciar.** Quando a extensão do
  navegador iniciava o daemon de novo no meio de uma atualização, o KGet podia tomá-lo por outro `kget` aberto e recusar
  uma vez, com `update_in_use`. Agora ele dá a um `kget` recém-aberto até 10 segundos para mostrar o que é. O
  `kget update` continua pedindo para parar um daemon em execução, e agora avisa também quando ele acabou de iniciar.

### es
- **`.msi` de Windows: una actualización ya no se detiene por un daemon que acaba de iniciarse.** Cuando la extensión
  del navegador iniciaba el daemon de nuevo en medio de una actualización, KGet podía tomarlo por otro `kget` abierto y
  negarse una vez, con `update_in_use`. Ahora da a un `kget` recién abierto hasta 10 segundos para mostrar qué es.
  `kget update` sigue pidiendo detener un daemon en ejecución, y ahora lo avisa también si acaba de iniciarse.
