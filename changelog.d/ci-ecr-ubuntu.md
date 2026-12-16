## Developer

### en
- CI and the release workflow pull the Ubuntu 22.04 container from `public.ecr.aws/docker/library/ubuntu:22.04`,
  AWS's mirror of the Docker official image (same digest), instead of Docker Hub, whose limit on anonymous pulls per
  IP made the Linux desktop app and package jobs fail on shared runners.

### pt-BR
- O CI e o workflow da release baixam o container Ubuntu 22.04 de `public.ecr.aws/docker/library/ubuntu:22.04`, o
  espelho da AWS da imagem oficial do Docker (mesmo digest), em vez do Docker Hub, cujo limite de pulls anônimos por
  IP fazia falhar os jobs do app desktop e dos pacotes Linux nos runners compartilhados.

### es
- El CI y el workflow de la release descargan el contenedor Ubuntu 22.04 de
  `public.ecr.aws/docker/library/ubuntu:22.04`, el espejo de AWS de la imagen oficial de Docker (mismo digest), en
  lugar de Docker Hub, cuyo límite de descargas anónimas por IP hacía fallar los trabajos de la app de escritorio y
  de los paquetes de Linux en los runners compartidos.
