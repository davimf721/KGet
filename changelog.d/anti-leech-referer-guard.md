## Added

### en
- **Automatic `Referer`:** HTTP and HTTPS file downloads send the URL's origin
  (`scheme://host[:port]/`) as `Referer`, for mirrors that reject requests without one. A
  `Referer` given with `-H` wins; `--no-auto-referer` or `optimization.auto_referer: false`
  turns it off.
  Contributed by [yehia2amer](https://github.com/yehia2amer) ([#13](https://github.com/davimf721/KGet/pull/13)).

### pt-BR
- **`Referer` automático:** downloads de arquivos por HTTP e HTTPS enviam a origem da URL
  (`scheme://host[:port]/`) como `Referer`, para espelhos que recusam pedidos sem ele. Um
  `Referer` informado com `-H` tem prioridade; `--no-auto-referer` ou
  `optimization.auto_referer: false` desativa o envio.
  Contribuição de [yehia2amer](https://github.com/yehia2amer) ([#13](https://github.com/davimf721/KGet/pull/13)).

### es
- **`Referer` automático:** las descargas de archivos por HTTP y HTTPS envían el origen de
  la URL (`scheme://host[:port]/`) como `Referer`, para los espejos que rechazan peticiones
  sin él. Un `Referer` indicado con `-H` tiene prioridad; `--no-auto-referer` o
  `optimization.auto_referer: false` lo desactiva.
  Contribución de [yehia2amer](https://github.com/yehia2amer) ([#13](https://github.com/davimf721/KGet/pull/13)).
