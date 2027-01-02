## Changed

### en
- **Secrets of links are not saved with unfinished downloads (`kget-gui`):** a link with a secret, such as a token, is
  saved without it, as passwords already were. That download does not go on after the app is closed and opened again:
  it says why and asks for the link. A list from an older version is cleaned when the app opens, unless `config.json`
  cannot be read or has the name of this setting wrong. A paused recording of a live stream can still be opened. To
  keep the secrets, turn off "Hide secrets in links" in the settings.

### pt-BR
- **Segredos dos links não são guardados com os downloads inacabados (`kget-gui`):** um link com segredo, como um
  token, é guardado sem ele, como já acontecia com as senhas. Esse download não continua depois que o app é fechado e
  aberto de novo: ele diz por quê e pede o link. A lista de uma versão antiga é limpa quando o app abre, a não ser que
  o `config.json` não possa ser lido ou tenha o nome dessa opção errado. Uma gravação pausada de transmissão ao vivo
  ainda pode ser aberta. Para manter os segredos, desative "Hide secrets in links" nas configurações.

### es
- **Los secretos de los enlaces no se guardan con las descargas sin terminar (`kget-gui`):** un enlace con un secreto,
  como un token, se guarda sin él, como ya pasaba con las contraseñas. Esa descarga no continúa después de cerrar y
  abrir la app: dice por qué y pide el enlace. La lista de una versión anterior se limpia cuando la app se abre, salvo
  que `config.json` no se pueda leer o tenga mal el nombre de esta opción. Una grabación en pausa de una transmisión
  en vivo todavía se puede abrir. Para conservar los secretos, desactiva "Hide secrets in links" en los ajustes.

## Developer

### en
- **Library:** `privacy::may_clean_links()` is public. It says whether the secrets of links that are already saved may
  be removed, and is `false` when in doubt.

### pt-BR
- **Biblioteca:** `privacy::may_clean_links()` é pública. Ela diz se os segredos dos links já guardados podem ser
  removidos e, na dúvida, é `false`.

### es
- **Biblioteca:** `privacy::may_clean_links()` es pública. Dice si los secretos de los enlaces ya guardados se pueden
  eliminar y, en caso de duda, es `false`.
