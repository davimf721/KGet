# Changelog fragments

Do not edit `CHANGELOG.md` or the translated CHANGELOGs in a pull request. Add one file
here instead, named after the card or the branch, for example `changelog.d/kge-75.md`.
Two pull requests then never change the same lines, so they do not conflict.

When a release is prepared, `scripts/changelog.py assemble X.Y.Z` writes every fragment
into the three CHANGELOGs as the `## [X.Y.Z]` section and deletes the fragments. If a
CHANGELOG still has an `[Unreleased]` section (`[Não lançado]`, `[Sin publicar]`), its
entries stay first and the section becomes `## [X.Y.Z]`. If `assemble` stops halfway,
undo it with `git checkout -- CHANGELOG.md translations/ changelog.d/` and run it again.

## Format

One or more sections. Each section has the same entries in English, Portuguese and Spanish:

```markdown
## Added

### en
- **Scheduled downloads:** `kget queue add <url> --at "HH:MM"` starts the download at that
  time. Continuation lines are indented by two spaces.

### pt-BR
- **Downloads agendados:** `kget queue add <url> --at "HH:MM"` começa o download nesse
  horário.

### es
- **Descargas programadas:** `kget queue add <url> --at "HH:MM"` inicia la descarga a esa
  hora.
```

- Sections, in the order they appear in the CHANGELOG: `Intro`, `Added`, `Changed`,
  `Fixed`, `Removed`, `Security`, `Developer`, `Upgrade notes`. The tool writes the
  Portuguese and Spanish headings (Adicionado, Añadido, ...).
- `Intro` is a short paragraph under the version heading, not a list. Only one fragment
  per release may have one; it usually comes with the version bump.
- Every section has `### en`, `### pt-BR` and `### es`, each with the same number of
  entries. An entry starts with `- `; its next lines start with two spaces.
- An entry for work from an outside contributor ends with the credit, in the three languages:
  `Contributed by [login](https://github.com/login) ([#13](https://github.com/davimf721/KGet/pull/13)).`
  (`Contribuição de`, `Contribución de`). The maintainer adds it when merging.
- Lines are at most 120 characters, with LF line endings and without tabs, trailing
  spaces or emoji. Hidden files (`.DS_Store`) and editor backups (`*~`, `*.swp`) are ignored.
- Inside a section, entries follow the fragment file names in natural order
  (`kge-9.md` before `kge-75.md`).

Check your fragment with `python3 scripts/changelog.py check` and see the result with
`python3 scripts/changelog.py preview`. CI runs the check on every pull request.
