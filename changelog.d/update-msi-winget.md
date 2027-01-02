## Fixed

### en
- **The update on Windows never restarts the computer:** when KGet was installed with the `.msi`, `kget update` let
  the installer restart Windows without asking if a file was in use. Now it does not, and says that the old version
  stays until you restart Windows yourself. The update inside the app already worked this way.
- **`kget update` no longer waits forever for winget:** if winget does not answer within 20 seconds, KGet stops it,
  says so and uses the `.msi` installer.

### pt-BR
- **A atualização no Windows nunca reinicia o computador:** no KGet instalado pelo `.msi`, o `kget update` deixava o
  instalador reiniciar o Windows sem perguntar se um arquivo estivesse em uso. Agora não deixa, e avisa que a versão
  antiga continua até você mesmo reiniciar o Windows. A atualização dentro do app já funcionava assim.
- **O `kget update` não espera mais o winget para sempre:** se o winget não responder em 20 segundos, o KGet o
  encerra, avisa e usa o instalador `.msi`.

### es
- **La actualización en Windows nunca reinicia el equipo:** en KGet instalado con el `.msi`, `kget update` dejaba que
  el instalador reiniciara Windows sin preguntar si un archivo estaba en uso. Ahora no lo permite, y avisa de que la
  versión antigua sigue hasta que reinicies Windows. La actualización dentro de la aplicación ya funcionaba así.
- **`kget update` ya no espera a winget para siempre:** si winget no responde en 20 segundos, KGet lo detiene, lo
  avisa y usa el instalador `.msi`.
