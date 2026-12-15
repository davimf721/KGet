## Developer

### en
- CI runs `cargo clippy --all-targets --features gui -- -D warnings` in the Linux desktop app job, so the desktop app
  code, including its Linux-only tray and D-Bus parts, is linted too.

### pt-BR
- O CI roda `cargo clippy --all-targets --features gui -- -D warnings` no job do app de desktop no Linux, então o
  código do app, inclusive a bandeja e o D-Bus que só existem no Linux, também passa pelo clippy.

### es
- El CI ejecuta `cargo clippy --all-targets --features gui -- -D warnings` en el job de la aplicación de escritorio en
  Linux, así que el código de la aplicación, incluidas la bandeja y D-Bus que solo existen en Linux, también pasa por
  clippy.
