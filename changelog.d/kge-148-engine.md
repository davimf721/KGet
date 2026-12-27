## Fixed

### en
- **`kget update` keeps the desktop app and the features you chose.** A `kget-gui` copied by hand
  is recognized as the desktop app, so its update is the new `kget-gui`, not the command-line
  `kget`. After `cargo install`, the update keeps the features KGet was installed with, such as
  `gui` or `torrent-native`.

### pt-BR
- **O `kget update` mantém o app e os recursos que você escolheu.** Um `kget-gui` copiado à mão é
  reconhecido como o app, então a atualização dele é o novo `kget-gui`, e não o `kget` de linha de
  comando. Depois de um `cargo install`, a atualização mantém os recursos com que o KGet foi
  instalado, como `gui` ou `torrent-native`.

### es
- **`kget update` conserva la app y las funciones que elegiste.** Un `kget-gui` copiado a mano se
  reconoce como la app, así que su actualización es el nuevo `kget-gui`, y no el `kget` de línea
  de comandos. Tras un `cargo install`, la actualización conserva las funciones con las que se
  instaló KGet, como `gui` o `torrent-native`.

## Developer

### en
- **Updating an open desktop app on Windows and Linux:** `kget::app_update` now works on every
  system. `support()` says whether the app can update this installation or which command to show,
  `start()` runs the update with the same events as on macOS, and `last_result()` tells the app
  that opens next how it ended. New `error` codes: `update_no_permission`, `update_bad_checksum`
  and `update_no_pkexec`.

### pt-BR
- **Atualizar o app aberto no Windows e no Linux:** `kget::app_update` agora funciona em todos os
  sistemas. `support()` diz se o app consegue atualizar esta instalação ou qual comando mostrar,
  `start()` faz a atualização com os mesmos eventos do macOS, e `last_result()` conta ao app que
  abre em seguida como ela terminou. Novos códigos de `error`: `update_no_permission`,
  `update_bad_checksum` e `update_no_pkexec`.

### es
- **Actualizar la app abierta en Windows y Linux:** `kget::app_update` ahora funciona en todos los
  sistemas. `support()` dice si la app puede actualizar esta instalación o qué comando mostrar,
  `start()` hace la actualización con los mismos eventos que en macOS, y `last_result()` le cuenta
  a la app que se abre después cómo terminó. Nuevos códigos de `error`: `update_no_permission`,
  `update_bad_checksum` y `update_no_pkexec`.
