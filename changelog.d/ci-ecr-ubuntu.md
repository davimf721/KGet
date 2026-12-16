## Developer

### en
- CI and the release workflow pull their containers (Ubuntu 22.04, and Arch Linux for the AUR check) from
  `public.ecr.aws/docker/library/`, AWS's mirror of the Docker official images (same digests), instead of Docker
  Hub, whose limit on anonymous pulls per IP made the Linux desktop app and package jobs fail on shared runners.

### pt-BR
- O CI e o workflow da release baixam seus containers (Ubuntu 22.04, e Arch Linux para a checagem do AUR) de
  `public.ecr.aws/docker/library/`, o espelho da AWS das imagens oficiais do Docker (mesmos digests), em vez do
  Docker Hub, cujo limite de pulls anônimos por IP fazia falhar os jobs do app desktop e dos pacotes Linux nos
  runners compartilhados.

### es
- El CI y el workflow de la release descargan sus contenedores (Ubuntu 22.04, y Arch Linux para la comprobación del
  AUR) de `public.ecr.aws/docker/library/`, el espejo de AWS de las imágenes oficiales de Docker (mismos digests), en
  lugar de Docker Hub, cuyo límite de descargas anónimas por IP hacía fallar los trabajos de la app de escritorio y
  de los paquetes de Linux en los runners compartidos.
