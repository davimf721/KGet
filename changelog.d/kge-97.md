## Added

### en
- **The daemon picks up config changes without a restart:** `kget daemon reload` makes the running daemon reread
  `config.json` (rules, tags, bandwidth limits and profiles) for the jobs it starts from then on; running jobs go on.
  `kget --rules add/remove/enable/disable` and the desktop app's Rules & Tags tab do it for you when a daemon is
  running. A `config.json` that is empty or cannot be read is refused and the daemon keeps its current settings, and
  `kget --rules` no longer saves over such a file. For clients, the daemon has a new `config.reload` method (protocol
  version 1, additive).

### pt-BR
- **O daemon aplica mudanças na configuração sem reiniciar:** `kget daemon reload` faz o daemon em execução reler o
  `config.json` (regras, tags, limites de banda e perfis) para os jobs que ele iniciar dali em diante; os jobs em
  andamento continuam. O `kget --rules add/remove/enable/disable` e a aba Rules & Tags do app de desktop já fazem isso
  quando há um daemon rodando. Um `config.json` vazio ou que não pode ser lido é recusado e o daemon mantém as
  configurações atuais, e o `kget --rules` não salva mais por cima de um arquivo assim. Para clientes, o daemon tem um
  novo método `config.reload` (versão 1 do protocolo, aditivo).

### es
- **El daemon aplica los cambios de configuración sin reiniciar:** `kget daemon reload` hace que el daemon en ejecución
  vuelva a leer `config.json` (reglas, etiquetas, límites de ancho de banda y perfiles) para los trabajos que inicie a
  partir de entonces; los trabajos en curso continúan. `kget --rules add/remove/enable/disable` y la pestaña Rules &
  Tags de la app de escritorio ya lo hacen cuando hay un daemon en ejecución. Un `config.json` vacío o que no se puede
  leer se rechaza y el daemon mantiene su configuración actual, y `kget --rules` ya no guarda encima de un archivo así.
  Para los clientes, el daemon tiene un nuevo método `config.reload` (versión 1 del protocolo, aditivo).
