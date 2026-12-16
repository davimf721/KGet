## Added

### en
- **Settings in the desktop app:** a Settings tab sets the proxy (type, host, port, user name), the speed limit,
  the connections per download, the torrent listening port and the downloads folder. They are saved in `config.json`,
  as `kget --save-config` saves them; the proxy password goes to the system keychain, never to the file. A save is
  refused, and the tab reloads, when `config.json` changed outside the app since the tab read it. With the daemon,
  the tab says to restart it to use the new settings.
- The desktop app remembers the downloads folder: the one chosen with Browse or in Settings is saved as
  `gui.download_dir` and used at the next start. Without it, the app starts in `daemon.download_dir`, else the
  system Downloads folder.

### pt-BR
- **Configurações no app de desktop:** uma aba Settings define o proxy (tipo, host, porta, usuário), o limite de
  velocidade, as conexões por download, a porta do torrent e a pasta de downloads. Elas são salvas no `config.json`,
  como o `kget --save-config` salva; a senha do proxy vai para o keychain do sistema, nunca para o arquivo. Salvar é
  recusado, e a aba recarrega, quando o `config.json` mudou fora do app desde que a aba o leu. Com o daemon, a aba
  avisa para reiniciá-lo para usar as novas configurações.
- O app de desktop lembra a pasta de downloads: a escolhida com Browse ou em Settings é salva como
  `gui.download_dir` e usada no próximo início. Sem ela, o app começa em `daemon.download_dir`, senão na pasta
  Downloads do sistema.

### es
- **Configuración en la app de escritorio:** una pestaña Settings define el proxy (tipo, host, puerto, usuario), el
  límite de velocidad, las conexiones por descarga, el puerto del torrent y la carpeta de descargas. Se guardan en
  `config.json`, como lo hace `kget --save-config`; la contraseña del proxy va al llavero del sistema, nunca al
  archivo. Guardar se rechaza, y la pestaña se recarga, cuando `config.json` cambió fuera de la app desde que la
  pestaña lo leyó. Con el daemon, la pestaña avisa que hay que reiniciarlo para usar la nueva configuración.
- La app de escritorio recuerda la carpeta de descargas: la elegida con Browse o en Settings se guarda como
  `gui.download_dir` y se usa en el próximo inicio. Sin ella, la app empieza en `daemon.download_dir`, si no en la
  carpeta Descargas del sistema.

## Developer

### en
- `Config::set_values` writes several settings to `config.json` in one write, all or none, keeping keys it does
  not know; `Config::gui_download_dir` gives the folder the desktop app starts in.

### pt-BR
- `Config::set_values` grava várias configurações no `config.json` de uma vez, todas ou nenhuma, mantendo as chaves
  que não conhece; `Config::gui_download_dir` dá a pasta em que o app de desktop começa.

### es
- `Config::set_values` escribe varias opciones en `config.json` de una vez, todas o ninguna, y conserva las claves
  que no conoce; `Config::gui_download_dir` da la carpeta en la que empieza la app de escritorio.
