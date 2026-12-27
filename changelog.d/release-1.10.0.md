## Intro

### en
**Read this before updating.** The first time KGet 1.10.0 opens the history, it removes secrets such as `?token=...`
from the links that are already saved there. **This cannot be undone.** To keep those links, quit KGet and put the line
`"privacy": {"hide_link_secrets": false}` in `config.json` before you update; where that file is, and the other steps,
are in the Upgrade notes below. KGet 1.9 has no command for this.
Leia em português: [CHANGELOG.pt-BR](https://github.com/davimf721/KGet/blob/main/translations/CHANGELOG.pt-BR.md).
Lee en español: [CHANGELOG.es](https://github.com/davimf721/KGet/blob/main/translations/CHANGELOG.es.md).
Also new: the apps for macOS, Windows and Linux update themselves from their own window, downloads in the macOS app go
on with the window closed, links with a pattern and the content of a ZIP are shown before the download, and torrents
no longer stay at 0% in silence.

### pt-BR
**Leia antes de atualizar.** Na primeira vez que o KGet 1.10.0 abre o histórico, ele remove segredos como `?token=...`
dos links que já estão guardados lá. **Isso não pode ser desfeito.** Para manter esses links, feche o KGet e coloque a
linha `"privacy": {"hide_link_secrets": false}` no `config.json` antes de atualizar; onde fica esse arquivo, e os outros
passos, estão nas Notas de atualização abaixo. O KGet 1.9 não tem um comando para isso.
Também há novidades: os apps de macOS, Windows e Linux se atualizam pela própria janela, os downloads do app de macOS
continuam com a janela fechada, links com padrão e o conteúdo de um ZIP aparecem antes do download, e os torrents não
ficam mais parados em 0% sem explicação.

### es
**Lee esto antes de actualizar.** La primera vez que KGet 1.10.0 abre el historial, quita secretos como `?token=...` de
los enlaces que ya están guardados allí. **No se puede deshacer.** Para conservar esos enlaces, cierra KGet y pon la
línea `"privacy": {"hide_link_secrets": false}` en `config.json` antes de actualizar; dónde está ese archivo, y los
demás pasos, están en las Notas de actualización, más abajo. KGet 1.9 no tiene un comando para esto.
También hay novedades: las apps de macOS, Windows y Linux se actualizan desde su propia ventana, las descargas de la app
de macOS siguen con la ventana cerrada, los enlaces con patrón y el contenido de un ZIP se ven antes de la descarga, y
los torrents ya no se quedan en 0% sin explicación.

## Upgrade notes

### en
- **macOS app:** 1.9.3 cannot update itself yet. Install this version by hand once: download the DMG and drag KGet to
  Applications. The next versions come from KGet > Check for Updates.
- **Daemon:** if you use `kget daemon`, restart it after updating: `kget daemon stop`, then `kget daemon`. A daemon that
  still runs 1.9 goes on saving whole links in the history.
- **Library (breaking):** `Config`, `TorrentConfig`, `BandwidthConfig`, `TorrentStats`, `JobInfo` and `HistoryEntry`
  have new public fields, and so does `JsonEvent::Saved` (`kept_existing`). Code that builds one of them field by
  field, or matches `Saved` without `..`, no longer compiles.

### pt-BR
- **App de macOS:** a 1.9.3 ainda não se atualiza sozinha. Instale esta versão à mão uma vez: baixe o DMG e arraste o
  KGet para Aplicativos. As próximas versões chegam por KGet > Check for Updates.
- **Daemon:** se você usa o `kget daemon`, reinicie-o depois de atualizar: `kget daemon stop` e depois `kget daemon`. Um
  daemon que ainda roda a 1.9 continua gravando links inteiros no histórico.
- **Biblioteca (quebra código):** `Config`, `TorrentConfig`, `BandwidthConfig`, `TorrentStats`, `JobInfo` e
  `HistoryEntry` têm campos públicos novos, e o `JsonEvent::Saved` também (`kept_existing`). Código que monta um deles
  campo a campo, ou que usa `Saved` em um `match` sem `..`, não compila mais.

### es
- **App de macOS:** la 1.9.3 todavía no se actualiza sola. Instala esta versión a mano una vez: descarga el DMG y
  arrastra KGet a Aplicaciones. Las próximas versiones llegan por KGet > Check for Updates.
- **Daemon:** si usas `kget daemon`, reinícialo después de actualizar: `kget daemon stop` y luego `kget daemon`. Un
  daemon que sigue con la 1.9 continúa guardando enlaces completos en el historial.
- **Biblioteca (rompe código):** `Config`, `TorrentConfig`, `BandwidthConfig`, `TorrentStats`, `JobInfo` y
  `HistoryEntry` tienen campos públicos nuevos, y `JsonEvent::Saved` también (`kept_existing`). El código que crea uno
  de ellos campo por campo, o que usa `Saved` en un `match` sin `..`, ya no compila.
