## Developer

### en
- **Changelog fragments:** a pull request adds its entry as `changelog.d/<card>.md`, in English, Portuguese and
  Spanish, instead of editing the three CHANGELOGs, so entries from parallel PRs no longer conflict.
  `scripts/changelog.py assemble X.Y.Z` writes them into the CHANGELOGs when a release is prepared, CI checks their
  format, and `release.sh --dry-run` shows the result and refuses to release while fragments are waiting.

### pt-BR
- **Fragmentos de changelog:** um pull request adiciona a sua entrada como `changelog.d/<card>.md`, em inglês,
  português e espanhol, em vez de editar os três CHANGELOGs, então entradas de PRs paralelos não entram mais em
  conflito. `scripts/changelog.py assemble X.Y.Z` as escreve nos CHANGELOGs ao preparar a release, o CI confere o
  formato, e o `release.sh --dry-run` mostra o resultado e recusa a release enquanto houver fragmentos esperando.

### es
- **Fragmentos de changelog:** un pull request añade su entrada como `changelog.d/<card>.md`, en inglés, portugués y
  español, en lugar de editar los tres CHANGELOGs, así que las entradas de PRs paralelos ya no entran en conflicto.
  `scripts/changelog.py assemble X.Y.Z` las escribe en los CHANGELOGs al preparar la release, el CI comprueba su
  formato y `release.sh --dry-run` muestra el resultado y rechaza la release mientras haya fragmentos pendientes.
