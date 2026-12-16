## Added

### en
- **Desktop app, a rule's command:** the Rules & Tags form has **Run** (the program and its arguments on one line,
  with `{path}`, `{name}`, `{url}` and `{size}`, and a preview of the list it reads) and **Run time limit**, checked
  like `kget --rules add`. A download's card says when a rule's command ran, or, in a warning color, why it failed.
- `WorkerToGuiMessage::RuleCommand` carries the `rule_command` event to frontends.

### pt-BR
- **App de desktop, comando de uma regra:** o formulário de Rules & Tags tem **Run** (o programa e os argumentos numa
  linha, com `{path}`, `{name}`, `{url}` e `{size}`, e uma prévia da lista que entendeu) e **Run time limit**,
  conferidos como no `kget --rules add`. O card do download diz quando o comando de uma regra rodou ou, em cor de
  aviso, por que ele falhou.
- `WorkerToGuiMessage::RuleCommand` leva o evento `rule_command` aos frontends.

### es
- **App de escritorio, comando de una regla:** el formulario de Rules & Tags tiene **Run** (el programa y sus
  argumentos en una línea, con `{path}`, `{name}`, `{url}` y `{size}`, y una vista previa de la lista que entendió) y
  **Run time limit**, comprobados como en `kget --rules add`. La tarjeta de la descarga dice cuándo se ejecutó el
  comando de una regla o, en color de aviso, por qué falló.
- `WorkerToGuiMessage::RuleCommand` lleva el evento `rule_command` a los frontends.
