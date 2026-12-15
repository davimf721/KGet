## Developer

### en
- `./release.sh --rehearse` runs the whole Release workflow on the current branch without publishing: every build,
  package and installer test runs, and a final job checks the files the release would publish (names, `SHA256SUMS`,
  notes, package-manager manifests) against `scripts/release-files.sh`. No tag, GitHub release, crates.io or Homebrew
  step runs; the files stay as workflow artifacts. Only the job that creates the release has write permission.

### pt-BR
- `./release.sh --rehearse` roda o workflow de release inteiro na branch atual sem publicar: todos os builds, pacotes
  e testes de instalador rodam, e um job final confere os arquivos que a release publicaria (nomes, `SHA256SUMS`,
  notas, manifestos dos gerenciadores de pacotes) contra o `scripts/release-files.sh`. Nenhum passo de tag, release no
  GitHub, crates.io ou Homebrew roda; os arquivos ficam como artefatos do workflow. Só o job que cria a release tem
  permissão de escrita.

### es
- `./release.sh --rehearse` ejecuta todo el workflow de release en la rama actual sin publicar: se ejecutan todas las
  compilaciones, los paquetes y las pruebas del instalador, y un job final comprueba los archivos que la release
  publicaría (nombres, `SHA256SUMS`, notas, manifiestos de los gestores de paquetes) con `scripts/release-files.sh`.
  No se ejecuta ningún paso de tag, release en GitHub, crates.io ni Homebrew; los archivos quedan como artefactos del
  workflow. Solo el job que crea la release tiene permiso de escritura.
