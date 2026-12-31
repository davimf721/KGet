## Fixed

### en
- **A file created at the last instant is no longer lost:** when another program created a file with the name of a
  download in the moment the download finished, KGet wrote over it. Now that file stays and the download gets a free
  name, such as `name (1)`. It applies to HTTP, turbo, FTP, SFTP and WebDAV. On disks that cannot rename in one step
  (exFAT and FAT32 on macOS), one case is left: a program that writes over the final name in the last instant loses
  its file.

### pt-BR
- **Um arquivo criado no último instante não se perde mais:** quando outro programa criava um arquivo com o nome de um
  download no momento em que o download terminava, o KGet gravava por cima. Agora esse arquivo fica e o download ganha
  um nome livre, como `nome (1)`. Vale para HTTP, turbo, FTP, SFTP e WebDAV. Em discos que não renomeiam num passo só
  (exFAT e FAT32 no macOS), resta um caso: um programa que grave por cima do nome final no último instante perde o
  arquivo dele.

### es
- **Un archivo creado en el último instante ya no se pierde:** cuando otro programa creaba un archivo con el nombre de
  una descarga en el momento en que la descarga terminaba, KGet escribía encima. Ahora ese archivo se conserva y la
  descarga recibe un nombre libre, como `nombre (1)`. Se aplica a HTTP, turbo, FTP, SFTP y WebDAV. En discos que no
  renombran en un solo paso (exFAT y FAT32 en macOS) queda un caso: un programa que escriba sobre el nombre final en el
  último instante pierde su archivo.
