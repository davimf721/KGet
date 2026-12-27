## Fixed

### en
- **`--max-peers` did nothing with the built-in torrent client:** it now limits the peers of each torrent. Without it
  the limit stays at 128. The `max_peers` of 50 that older versions saved in `config.json` is not taken for a choice.
- **Torrent peers over IPv6:** the built-in client now accepts connections over IPv6 too, not only IPv4.

### pt-BR
- **`--max-peers` não fazia nada no cliente de torrent embutido:** agora limita os peers de cada torrent. Sem ele, o
  limite continua em 128. O `max_peers` de 50 que versões antigas gravaram no `config.json` não conta como escolha.
- **Peers de torrent por IPv6:** o cliente embutido agora aceita conexões também por IPv6, não só por IPv4.

### es
- **`--max-peers` no hacía nada en el cliente torrent integrado:** ahora limita los peers de cada torrent. Sin él, el
  límite sigue en 128. El `max_peers` de 50 que versiones antiguas guardaron en `config.json` no cuenta como elección.
- **Peers de torrent por IPv6:** el cliente integrado ahora acepta conexiones también por IPv6, no solo por IPv4.
