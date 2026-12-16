## Added

### en
- **Desktop app, when the queue finishes:** with the daemon, the sidebar shows what happens when the queue finishes,
  and **Change** picks nothing, shut down, sleep or a command, once or every time. A shutdown or sleep counting down
  shows on top of every tab with **Cancel**, and the app asks the system to draw attention to its window.
- `DownloadCommand::SetWhenDone` and `DownloadCommand::CancelWhenDone`, answered with the new
  `WorkerToGuiMessage::WhenDone` (sent only with a daemon that has the setting).

### pt-BR
- **App de desktop, quando a fila terminar:** com o daemon, a barra lateral mostra o que acontece quando a fila
  terminar, e **Change** escolhe nada, desligar, suspender ou um comando, uma vez ou sempre. Um desligamento ou uma
  suspensão em contagem aparece por cima de todas as abas com **Cancel**, e o app pede ao sistema para chamar a atenção
  para a janela.
- `DownloadCommand::SetWhenDone` e `DownloadCommand::CancelWhenDone`, respondidos com a nova
  `WorkerToGuiMessage::WhenDone` (enviada só com um daemon que tem a configuração).

### es
- **App de escritorio, cuando termine la cola:** con el daemon, la barra lateral muestra qué pasa cuando termine la
  cola, y **Change** elige nada, apagar, suspender o un comando, una vez o siempre. Un apagado o una suspensión en
  cuenta atrás aparece encima de todas las pestañas con **Cancel**, y la app pide al sistema que llame la atención
  sobre su ventana.
- `DownloadCommand::SetWhenDone` y `DownloadCommand::CancelWhenDone`, respondidos con el nuevo
  `WorkerToGuiMessage::WhenDone` (enviado solo con un daemon que tiene la opción).
