# Guía de Contribución para KGet

[English](../CONTRIBUTING.md) | [Português](CONTRIBUTING.pt-BR.md) | [Español](CONTRIBUTING.es.md)

En primer lugar, ¡gracias por considerar contribuir a KGet! Son personas como tú las que hacen que KGet sea una herramienta increíble.

## Código de Conducta

Este proyecto y todos sus participantes se rigen por nuestro [Código de Conducta](../CODE_OF_CONDUCT.md). Al participar, se espera que cumplas con este código. Por favor, reporta cualquier comportamiento inaceptable a [davimf721@gmail.com](mailto:davimf721@gmail.com).

## ¿Cómo Puedo Contribuir?

### Reportando Bugs

Antes de crear reportes de bugs, por favor verifica los issues existentes, ya que podrías descubrir que no necesitas crear uno nuevo. Cuando estés creando un reporte de bug, por favor incluye tantos detalles como sea posible:

* Usa un título claro y descriptivo
* Describe los pasos exactos que reproducen el problema
* Proporciona ejemplos específicos para demostrar los pasos
* Describe el comportamiento observado después de seguir los pasos
* Explica qué comportamiento esperabas ver y por qué
* Incluye capturas de pantalla si es posible
* Incluye la versión de KGet que estás usando
* Incluye tu sistema operativo y versión

### Sugiriendo Mejoras

Si tienes una sugerencia para el proyecto, ¡nos encantaría escucharla! Solo sigue estos pasos:

* Usa un título claro y descriptivo
* Proporciona una descripción paso a paso de la mejora sugerida
* Proporciona ejemplos específicos para demostrar los pasos
* Describe el comportamiento actual y explica qué comportamiento esperabas ver
* Explica por qué esta mejora sería útil para la mayoría de los usuarios de KGet

### Pull Requests

* Completa la plantilla requerida
* No incluyas números de issues en el título del PR
* Incluye capturas de pantalla y GIFs animados en tu pull request cuando sea posible
* Sigue la guía de estilo de Rust
* Incluye pruebas bien estructuradas y documentadas
* Documenta el nuevo código
* Termina todos los archivos con una nueva línea

## Proceso de Desarrollo

1. Haz un fork del repositorio
2. Clona tu fork: `git clone https://github.com/tu-usuario/KGet.git`
3. Crea tu rama de feature: `git checkout -b feature/mi-nueva-feature`
4. Realiza tus cambios
5. Ejecuta las pruebas: `cargo test`
6. Formatea tu código: `cargo fmt`
7. Verifica con clippy: `cargo clippy`
8. Haz commit de tus cambios: `git commit -am 'Añade alguna feature'`
9. Haz push a la rama: `git push origin feature/mi-nueva-feature`
10. Envía un pull request

## Desarrollo con Docker (recomendado para contribuidores)

Proporcionamos un `Dockerfile` y `docker-compose.yml` para que el desarrollo sea reproducible entre máquinas. El contenedor incluye la toolchain de Rust y herramientas comunes para que los contribuidores puedan compilar, probar y ejecutar ejemplos sin instalar dependencias en el host.

Flujo básico

```bash
# Construir la imagen de desarrollo
docker build -t kget-dev .

# Iniciar un shell interactivo montado al repositorio (Linux/macOS)
docker run --rm -it -v "$(pwd)":/work -w /work kget-dev bash

# Windows PowerShell
docker run --rm -it -v ${PWD}:/work -w /work kget-dev powershell
```

Comandos comunes sin entrar en el contenedor:

```bash
# Build
docker run --rm -v "$(pwd)":/work -w /work kget-dev cargo build

# Ejecutar pruebas
docker run --rm -v "$(pwd)":/work -w /work kget-dev cargo test

# Ejecutar el ejemplo que demuestra el uso como librería
docker run --rm -v "$(pwd)":/work -w /work kget-dev cargo run --example lib_usage
```

Usando `docker-compose`:

```bash
docker-compose up --build
```

Notas y recomendaciones

- La imagen de desarrollo está enfocada en CLI, CI y tests. Ejecutar la GUI dentro de un contenedor requiere X11/Wayland o forwarding específico del sistema operativo (no habilitado por defecto).
- Si quieres probar la GUI desde un contenedor en Linux, reenvía X11 y construye/ejecuta con la feature `gui`:

```bash
# Construir la imagen con GUI (opcional)
docker build -t kget-gui .

# Ejecutar con reenvío X11 (ejemplo Linux)
docker run --rm -it \
    -e DISPLAY=$DISPLAY \
    -v /tmp/.X11-unix:/tmp/.X11-unix \
    -v "$(pwd)":/work -w /work kget-gui cargo run --features gui -- --gui
```

- El montaje de volumen (`-v "$(pwd)":/work`) te permite editar archivos en el host y compilar/probar dentro del contenedor, manteniendo consistencia con CI y otros contribuidores.

## Espacio en disco y `target/`

Los builds ocupan varios GB, y cada worktree de git tiene su propio `target/`. Para
ver cuánto se usa y elegir qué borrar (macOS/Linux):

```bash
./scripts/clean-space.sh --dry-run   # solo lista
./scripts/clean-space.sh             # lista y pregunta antes de borrar nada
```

Deja `target/` donde Cargo lo crea, dentro del checkout. Si el disco interno es
pequeño, pon el checkout entero en un disco externo con formato APFS (macOS) u otro
sistema de archivos nativo. Evita exFAT: macOS crea archivos `._*` en él, lo que puede
romper builds. `build-native-macos.sh` lee `target/release` directamente, así que no
funciona con `CARGO_TARGET_DIR` apuntando a otro lugar.

## Entradas del changelog

No edites `CHANGELOG.md` ni los CHANGELOGs traducidos en un pull request. En su lugar,
añade un fragmento: un archivo en `changelog.d/` con el nombre de la tarjeta o de la rama
(por ejemplo `changelog.d/kge-75.md`), con la entrada en inglés, portugués y español. Cada
PR escribe su propio archivo, así que las entradas del changelog nunca entran en
conflicto. El formato está en [changelog.d/README.md](../changelog.d/README.md);
compruébalo con `python3 scripts/changelog.py check` y mira el resultado con
`python3 scripts/changelog.py preview`. El CI ejecuta la misma comprobación.

## Fusionar contribuciones externas (mantenedores)

Añade a la persona a `CONTRIBUTORS.md` (nombre, qué aportó, número del PR) y termina su entrada del
changelog con el crédito que muestra [changelog.d/README.md](../changelog.d/README.md).
`./release.sh --dry-run` avisa de los PR fusionados que faltan en `CONTRIBUTORS.md`.

## Publicar una versión (mantenedores)

GitHub Actions compila y publica todas las versiones. No se compila nada en tu
máquina y no hace falta Docker.

1. Abre un PR que ponga la nueva versión en `Cargo.toml`, `crates/kget-ffi/Cargo.toml`, `Cargo.lock`,
   `macos-app/KGet/Info.plist`, `macos-app/ShareExtension/Info.plist`,
   `browser-extension/manifest.json`,
   y ejecute `python3 scripts/changelog.py assemble X.Y.Z` (con `--date AAAA-MM-DD` para otro
   día). Escribe los fragmentos en los tres CHANGELOGs como la sección `## [X.Y.Z]`, que se
   convierte en las notas de la release, y borra los fragmentos. Para un párrafo de
   introducción bajo el título, añade antes un fragmento con la sección `Intro`.
   `./release.sh --dry-run` rechaza la release mientras haya fragmentos pendientes y muestra
   lo que escribiría `assemble`.
2. Fusiónalo y espera a que el CI pase en `main`.
3. Con `main` actualizada, ejecuta `./release.sh --dry-run` para comprobarlo todo y luego
   `./release.sh`. Pide confirmación e inicia el workflow Release.
4. El workflow compila todas las plataformas, crea el tag `vX.Y.Z` y la release en GitHub,
   publica en crates.io y actualiza el tap de Homebrew.

No crees ni envíes el tag por tu cuenta: el workflow solo lo crea cuando todos los
builds han pasado. Si crates.io o Homebrew falla después de publicar la release, usa
"Re-run failed jobs" en esa ejecución.

Para probar un build de macOS sin publicar, usa `./release.sh --local-build`.

## Guías de Estilo

### Mensajes de Commit de Git

* Usa el tiempo presente ("Añade feature" no "Añadida feature")
* Usa el modo imperativo ("Mover cursor a..." no "Mueve cursor a...")
* Limita la primera línea a 72 caracteres o menos
* Referencia issues y pull requests libremente después de la primera línea
* Considera comenzar el mensaje del commit con un emoji aplicable:
    * 🎨 `:art:` al mejorar el formato/estructura del código
    * 🐎 `:racehorse:` al mejorar el rendimiento
    * 🚱 `:non-potable_water:` al corregir memory leaks
    * 📝 `:memo:` al escribir documentación
    * 🐛 `:bug:` al corregir un bug
    * 🔥 `:fire:` al eliminar código o archivos
    * 💚 `:green_heart:` al corregir el build del CI
    * ✅ `:white_check_mark:` al añadir pruebas
    * 🔒 `:lock:` al tratar con seguridad
    * ⬆️ `:arrow_up:` al actualizar dependencias
    * ⬇️ `:arrow_down:` al hacer downgrade de dependencias

### Guía de Estilo de Rust

* Usa `cargo fmt` para formatear tu código
* Sigue las [Directrices de la API de Rust](https://rust-lang.github.io/api-guidelines/)
* Usa nombres de variables significativos
* Escribe documentación para APIs públicas
* Añade pruebas para nueva funcionalidad
* Mantén las funciones pequeñas y enfocadas
* Usa manejo de errores en lugar de pánicos
* Sigue las convenciones de nomenclatura de la biblioteca estándar

### Guía de Estilo de Documentación

* Usa [Markdown](https://daringfireball.net/projects/markdown/) para documentación
* Referencia funciones, clases y módulos en backticks
* Usa enlaces de sección al referirte a otras partes de la documentación
* Incluye ejemplos de código cuando sea posible
* Mantén la longitud de línea en un máximo de 80 caracteres
* Usa textos descriptivos para enlaces en lugar de "clic aquí"

## Notas Adicionales

### Etiquetas de Issues y Pull Requests

* `bug` - Algo no está funcionando
* `mejora` - Nueva feature o solicitud
* `documentación` - Mejoras o adiciones a la documentación
* `buen primer issue` - Bueno para principiantes
* `se necesita ayuda` - Se necesita atención extra
* `pregunta` - Se solicita más información
* `inválido` - Algo está mal
* `no se arreglará` - No se trabajará en esto

## Reconocimiento

Cuando se fusiona tu pull request, el mantenedor añade tu nombre y lo que aportaste a
[CONTRIBUTORS.md](../CONTRIBUTORS.md) y, si el cambio tiene una entrada en el changelog, te acredita en
ella; así el crédito aparece también en las notas de la release. No tienes que pedirlo ni hacer nada.

¡Gracias por contribuir a KGet!
