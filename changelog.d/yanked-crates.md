## Developer

### en
- **No withdrawn dependencies:** seven packages were at versions that their authors withdrew from crates.io (`serde`,
  `serde_core`, `serde_derive`, `async-executor`, `clipboard-win`, `owned_ttf_parser` and `pin-project-lite`). They are
  now at fixed versions. The one in `async-executor`, used by the Linux desktop app, could in rare cases use memory
  already freed when a D-Bus connection closed.

### pt-BR
- **Sem dependências retiradas:** sete pacotes estavam em versões que os autores retiraram do crates.io (`serde`,
  `serde_core`, `serde_derive`, `async-executor`, `clipboard-win`, `owned_ttf_parser` e `pin-project-lite`). Agora estão
  em versões corrigidas. O defeito do `async-executor`, usado pelo app de desktop no Linux, podia em casos raros usar
  memória já liberada quando uma conexão D-Bus fechava.

### es
- **Sin dependencias retiradas:** siete paquetes estaban en versiones que sus autores retiraron de crates.io (`serde`,
  `serde_core`, `serde_derive`, `async-executor`, `clipboard-win`, `owned_ttf_parser` y `pin-project-lite`). Ahora están
  en versiones corregidas. El fallo de `async-executor`, usado por la app de escritorio en Linux, podía en casos raros
  usar memoria ya liberada al cerrarse una conexión D-Bus.
