## Developer

### en
- **CI no longer downloads the winget and Scoop schemas to check the manifests:** they are in `packaging/schemas/`,
  so an outage of GitHub's file server does not fail the job. `scripts/package-schemas.sh` checks and updates them.

### pt-BR
- **O CI não baixa mais os schemas do winget e do Scoop para conferir os manifestos:** eles ficam em
  `packaging/schemas/`, e uma queda do servidor de arquivos do GitHub não reprova o job.
  `scripts/package-schemas.sh` confere e atualiza os arquivos.

### es
- **El CI ya no descarga los schemas de winget y Scoop para comprobar los manifiestos:** están en
  `packaging/schemas/`, y una caída del servidor de archivos de GitHub no hace fallar el job.
  `scripts/package-schemas.sh` los comprueba y actualiza.
