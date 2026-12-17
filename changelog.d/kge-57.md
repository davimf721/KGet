## Developer

### en
- The release workflow can sign the macOS app with a Developer ID certificate (hardened runtime, secure timestamp)
  and notarize and staple both the app and the DMG, with an App Store Connect API key. It runs only when the five
  `APPLE_*` repository secrets are set and is skipped without an error when none is; packaging/README.md lists them
  and how to get each. No secret is set yet, so the DMG is unchanged.

### pt-BR
- O workflow da release pode assinar o app macOS com um certificado Developer ID (hardened runtime, timestamp
  seguro) e notarizar e grampear (staple) o app e o DMG, com uma chave da API do App Store Connect. Só roda quando
  os cinco segredos `APPLE_*` do repositório existem e é pulado sem erro quando nenhum existe; o packaging/README.md
  lista os segredos e como obter cada um. Nenhum está definido ainda, então o DMG não muda.

### es
- El workflow de la release puede firmar la app de macOS con un certificado Developer ID (hardened runtime,
  timestamp seguro) y notarizar y grapar (staple) la app y el DMG, con una clave de la API de App Store Connect.
  Solo se ejecuta cuando existen los cinco secretos `APPLE_*` del repositorio y se omite sin error cuando no existe
  ninguno; packaging/README.md los enumera y explica cómo obtener cada uno. Todavía no hay ninguno definido, así que
  el DMG no cambia.
