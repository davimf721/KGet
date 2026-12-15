## Fixed

### en
- `kget --via-daemon` without `--at`: the first Ctrl+C said "Stopping... partial data is kept" but did nothing, and
  only a second Ctrl+C quit. It now stops following at once (exit 130), the download keeps running in the daemon, and
  the message says so and shows `kget queue list` and `kget queue cancel <id>`.

### pt-BR
- `kget --via-daemon` sem `--at`: o primeiro Ctrl+C dizia "Stopping... partial data is kept", mas não fazia nada, e
  só um segundo Ctrl+C saía. Agora ele para de acompanhar na hora (saída 130), o download continua rodando no daemon,
  e a mensagem diz isso e mostra `kget queue list` e `kget queue cancel <id>`.

### es
- `kget --via-daemon` sin `--at`: el primer Ctrl+C decía "Stopping... partial data is kept", pero no hacía nada, y
  solo un segundo Ctrl+C salía. Ahora deja de seguirla al instante (salida 130), la descarga sigue en marcha en el
  daemon, y el mensaje lo dice y muestra `kget queue list` y `kget queue cancel <id>`.
