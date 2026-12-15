## Added

### en
- **Windows installer:** `KGet-<version>-windows-x64.msi` installs KGet into Program Files with a Start menu
  shortcut, adds `kget` to PATH (optional, on by default), registers `kget://` links and uninstalls from Apps and
  features. It is not code-signed yet, so SmartScreen may ask for confirmation.
- `kget-gui` accepts `kget://download?url=<percent-encoded URL>` and `kget://host/path` links, the same ones the macOS
  app reads, and fills in the URL they point to.

### pt-BR
- **Instalador para Windows:** `KGet-<versão>-windows-x64.msi` instala o KGet em Arquivos de Programas com atalho no
  menu Iniciar, adiciona o `kget` ao PATH (opcional, ligado por padrão), registra os links `kget://` e se desinstala
  por Aplicativos instalados. Ainda não tem assinatura digital, então o SmartScreen pode pedir confirmação.
- O `kget-gui` aceita links `kget://download?url=<URL codificada>` e `kget://host/caminho`, os mesmos que o app do
  macOS lê, e preenche a URL para a qual eles apontam.

### es
- **Instalador para Windows:** `KGet-<versión>-windows-x64.msi` instala KGet en Archivos de programa con un acceso
  directo en el menú Inicio, añade `kget` al PATH (opcional, activado por defecto), registra los enlaces `kget://` y se
  desinstala desde Aplicaciones instaladas. Todavía no tiene firma digital, así que SmartScreen puede pedir
  confirmación.
- `kget-gui` acepta enlaces `kget://download?url=<URL codificada>` y `kget://host/ruta`, los mismos que lee la app de
  macOS, y escribe la URL a la que apuntan.

## Developer

### en
- CI builds the Windows installer, installs it silently, checks the files, the Start menu shortcut, PATH and the
  `kget://` registration, then uninstalls it and checks that they are gone. The release runs the same check.

### pt-BR
- O CI gera o instalador do Windows, instala em modo silencioso, confere os arquivos, o atalho do menu Iniciar, o PATH
  e o registro do `kget://`, depois desinstala e confere que tudo saiu. A release faz a mesma checagem.

### es
- El CI genera el instalador de Windows, lo instala en modo silencioso, comprueba los archivos, el acceso directo del
  menú Inicio, el PATH y el registro de `kget://`, luego lo desinstala y comprueba que todo se eliminó. La release
  hace la misma comprobación.
