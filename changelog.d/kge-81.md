## Fixed

### en
- **Pause and cancel stop FTP and SFTP downloads mid-file.** Before, they only took effect when the file ended. Now
  the transfer stops within a second (also when an FTP server stops sending, or on a slow SFTP link), the `.part` file
  is kept, and resuming continues from where it stopped. Ctrl+C in the CLI now cancels an FTP or SFTP download cleanly
  instead of exiting at once.

### pt-BR
- **Pausar e cancelar param downloads FTP e SFTP no meio do arquivo.** Antes, só tinham efeito quando o arquivo
  terminava. Agora a transferência para em menos de um segundo (também quando um servidor FTP para de enviar, ou num
  link SFTP lento), o arquivo `.part` é mantido e retomar continua de onde parou. Ctrl+C na CLI agora cancela um
  download FTP ou SFTP de forma limpa, em vez de sair na hora.

### es
- **Pausar y cancelar detienen las descargas FTP y SFTP a mitad del archivo.** Antes, solo tenían efecto cuando el
  archivo terminaba. Ahora la transferencia se detiene en menos de un segundo (también cuando un servidor FTP deja de
  enviar, o en un enlace SFTP lento), el archivo `.part` se conserva y reanudar continúa desde donde se detuvo. Ctrl+C
  en la CLI ahora cancela una descarga FTP o SFTP de forma limpia, en lugar de salir de inmediato.
