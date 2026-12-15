## Fixed

### en
- **A second Ctrl+C no longer cuts a save short.** When it quits at once (the macOS app pauses with one signal and
  cancels with a second), KGet first lets a resume-state or config save in progress finish, for at most 2 s, so no
  temporary file is left behind. The `.kget` resume state was already replaced atomically; it is now also flushed to
  disk before the swap, so a crash or power loss right after a save cannot leave it empty.

### pt-BR
- **Um segundo Ctrl+C não interrompe mais um salvamento.** Quando sai na hora (o app do Mac pausa com um sinal e
  cancela com um segundo), o KGet primeiro deixa terminar um salvamento do estado de retomada ou da configuração em
  andamento, por no máximo 2 s, então nenhum arquivo temporário fica para trás. O estado de retomada `.kget` já era
  substituído de forma atômica; agora ele também é gravado no disco antes da troca, então uma queda ou falta de
  energia logo depois de um salvamento não o deixa vazio.

### es
- **Un segundo Ctrl+C ya no corta un guardado.** Cuando sale de inmediato (la app de Mac pausa con una señal y
  cancela con una segunda), KGet primero deja terminar un guardado del estado de reanudación o de la configuración en
  curso, como máximo 2 s, así que no queda ningún archivo temporal. El estado de reanudación `.kget` ya se reemplazaba
  de forma atómica; ahora también se escribe en el disco antes del cambio, así que una caída o un corte de luz justo
  después de un guardado no lo deja vacío.
