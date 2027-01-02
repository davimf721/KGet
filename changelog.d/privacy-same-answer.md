## Fixed

### en
- **A link inside a parameter whose secret comes after its `#`:** the history hid that secret, but
  `link_secret_removed` said the link was whole, so an app could offer to download it again and fail. Both now
  give the same answer for every link.

### pt-BR
- **Um link dentro de um parâmetro com o segredo depois do `#` dele:** o histórico escondia esse segredo, mas
  `link_secret_removed` dizia que o link estava inteiro, e um app podia oferecer baixar de novo e falhar. As
  duas agora dão a mesma resposta para todo link.

### es
- **Un enlace dentro de un parámetro con el secreto después de su `#`:** el historial ocultaba ese secreto,
  pero `link_secret_removed` decía que el enlace estaba entero, y una app podía ofrecer descargarlo de nuevo y
  fallar. Ahora las dos dan la misma respuesta para todo enlace.

## Added

### en
- **`kget config privacy --json` says whether the setting was read for sure:** the new `setting_sure` is false
  when `config.json` could not be read or has the name of the setting written wrong. Until then only the text
  for people said so.

### pt-BR
- **`kget config privacy --json` diz se a opção foi lida com certeza:** o novo `setting_sure` é false quando o
  `config.json` não pôde ser lido ou tem o nome da opção escrito errado. Até aqui só o texto para pessoas dizia
  isso.

### es
- **`kget config privacy --json` indica si la opción se leyó con certeza:** el nuevo `setting_sure` es false
  cuando `config.json` no se pudo leer o tiene el nombre de la opción mal escrito. Hasta ahora solo lo decía el
  texto para personas.

## Changed

### en
- **`kget config privacy --json` answers when `config.json` cannot be read:** it used to fail with exit code 1
  and no JSON line. It now prints its line and exits 0, with `setting_sure` false and `hide_link_secrets` as
  KGet uses it (the default, true). A program that took the failure as the sign of a broken file must read
  `setting_sure`. `--seen <number> --json` now records what the user was told in that case too; it used to fail
  without recording. Without `--json` the command fails as before, and records nothing.

### pt-BR
- **`kget config privacy --json` responde quando o `config.json` não pode ser lido:** antes falhava com código
  de saída 1 e sem linha JSON. Agora imprime a linha e sai com 0, com `setting_sure` false e
  `hide_link_secrets` como o KGet o usa (o padrão, true). Um programa que tomava a falha como sinal de arquivo
  quebrado deve ler `setting_sure`. `--seen <número> --json` agora também grava, nesse caso, o que foi avisado;
  antes falhava sem gravar. Sem `--json` o comando falha como antes, e não grava nada.

### es
- **`kget config privacy --json` responde cuando `config.json` no se puede leer:** antes fallaba con código de
  salida 1 y sin línea JSON. Ahora imprime la línea y sale con 0, con `setting_sure` en false y
  `hide_link_secrets` como KGet lo usa (el valor por defecto, true). Un programa que tomaba el fallo como señal
  de archivo roto debe leer `setting_sure`. `--seen <número> --json` ahora también registra, en ese caso, lo
  avisado; antes fallaba sin registrar. Sin `--json` el comando falla como antes, y no registra nada.
