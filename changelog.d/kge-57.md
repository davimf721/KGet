## Developer

### en
- The release workflow can sign the macOS app with a Developer ID certificate (hardened runtime, secure timestamp)
  and notarize and staple the DMG. It runs only when the five `APPLE_*` repository secrets are set and is skipped
  without an error when none is; packaging/README.md lists them. No secret is set yet, so the DMG is unchanged.

### pt-BR
- O workflow da release pode assinar o app macOS com um certificado Developer ID (hardened runtime, timestamp
  seguro) e notarizar e grampear (staple) o DMG. Só roda quando os cinco segredos `APPLE_*` do repositório existem e
  é pulado sem erro quando nenhum existe; o packaging/README.md lista os segredos. Nenhum está definido ainda, então
  o DMG não muda.

### es
- El workflow de la release puede firmar la app de macOS con un certificado Developer ID (hardened runtime,
  timestamp seguro) y notarizar y grapar (staple) el DMG. Solo se ejecuta cuando existen los cinco secretos
  `APPLE_*` del repositorio y se omite sin error cuando no existe ninguno; packaging/README.md los enumera. Todavía
  no hay ninguno definido, así que el DMG no cambia.
