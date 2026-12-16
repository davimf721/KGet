## Developer

### en
- CI builds a test DMG of the macOS app for each pull request that changes `macos-app/`, `src/` or the app build,
  and keeps it 7 days as the run's `macos-dmg-test` artifact: download it from the run's Summary page and try the
  change without building on a Mac. Nothing is released or tagged. The build steps are shared with the release DMG
  (`.github/actions/macos-dmg`).

### pt-BR
- O CI gera um DMG de teste do app macOS em cada pull request que muda `macos-app/`, `src/` ou o build do app, e o
  guarda por 7 dias como o artefato `macos-dmg-test` do run: baixe na página Summary do run e teste a mudança sem
  compilar no Mac. Nada é publicado nem recebe tag. Os passos do build são os mesmos do DMG da release
  (`.github/actions/macos-dmg`).

### es
- El CI genera un DMG de prueba de la app de macOS en cada pull request que cambia `macos-app/`, `src/` o el build de
  la app, y lo guarda 7 días como el artefacto `macos-dmg-test` del run: descárgalo en la página Summary del run y
  prueba el cambio sin compilar en el Mac. No se publica nada ni se crea ninguna tag. Los pasos del build son los
  mismos del DMG de la release (`.github/actions/macos-dmg`).
