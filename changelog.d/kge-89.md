## Developer

### en
- Every release attaches `KGet-<version>-package-manifests.tar.gz` with ready-to-submit manifests for winget (the
  MSI), Scoop (the Windows executables) and the AUR (`kget-bin`, from the .deb), filled with the release's URLs and
  SHA-256 by `scripts/package-manifests.py`. Nothing is submitted automatically; `packaging/README.md` describes each
  step. CI checks the manifests against the winget and Scoop schemas, runs `winget validate`, and builds, checks
  (`namcap`) and installs the AUR package in Arch Linux.

### pt-BR
- Toda release anexa `KGet-<versão>-package-manifests.tar.gz` com manifestos prontos para enviar ao winget (o MSI), ao
  Scoop (os executáveis do Windows) e ao AUR (`kget-bin`, a partir do .deb), preenchidos com as URLs e o SHA-256 da
  release pelo `scripts/package-manifests.py`. Nada é enviado automaticamente; o `packaging/README.md` descreve cada
  passo. O CI confere os manifestos contra os schemas do winget e do Scoop, roda o `winget validate` e, no Arch Linux,
  compila, confere (`namcap`) e instala o pacote do AUR.

### es
- Cada release adjunta `KGet-<versión>-package-manifests.tar.gz` con manifiestos listos para enviar a winget (el
  MSI), Scoop (los ejecutables de Windows) y AUR (`kget-bin`, a partir del .deb), rellenados con las URL y el SHA-256
  de la release por `scripts/package-manifests.py`. No se envía nada automáticamente; `packaging/README.md` describe
  cada paso. El CI comprueba los manifiestos con los esquemas de winget y Scoop, ejecuta `winget validate` y, en Arch
  Linux, compila, comprueba (`namcap`) e instala el paquete de AUR.
