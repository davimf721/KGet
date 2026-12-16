## Added

### en
- **Desktop app accepts every link the CLI does:** `hf://`, `ollama://` and video pages can be added from the form.
  A link the engine cannot download now fails on its card with the reason, instead of being refused by the form.
- **Desktop app shows the whole error:** hovering the error on a card shows all of it, and a Copy error button copies
  it.

### pt-BR
- **O app de desktop aceita todo link que a CLI aceita:** `hf://`, `ollama://` e páginas de vídeo podem ser
  adicionados pelo formulário. Um link que o motor não consegue baixar agora falha no card com o motivo, em vez de
  ser recusado pelo formulário.
- **O app de desktop mostra o erro completo:** passar o mouse sobre o erro de um card mostra o texto inteiro, e um
  botão Copy error copia o erro.

### es
- **La app de escritorio acepta todo enlace que acepta la CLI:** `hf://`, `ollama://` y páginas de video se pueden
  añadir desde el formulario. Un enlace que el motor no puede descargar ahora falla en su tarjeta con el motivo, en
  vez de ser rechazado por el formulario.
- **La app de escritorio muestra el error completo:** al pasar el ratón sobre el error de una tarjeta se ve entero, y
  un botón Copy error lo copia.

## Fixed

### en
- Desktop app: closing the window (when no tray keeps KGet running) or choosing Quit KGet in the tray now asks first
  if local downloads are running, instead of stopping them at once. With the daemon nothing is asked, since its
  downloads continue.

### pt-BR
- App de desktop: fechar a janela (quando nenhuma bandeja mantém o KGet aberto) ou escolher Quit KGet na bandeja agora
  pergunta antes se houver downloads locais rodando, em vez de pará-los na hora. Com o daemon nada é perguntado,
  porque os downloads dele continuam.

### es
- App de escritorio: cerrar la ventana (cuando ninguna bandeja mantiene KGet abierto) o elegir Quit KGet en la bandeja
  ahora pregunta antes si hay descargas locales en curso, en vez de detenerlas de inmediato. Con el daemon no se
  pregunta nada, porque sus descargas continúan.
