# Contributing to KGet

[English](CONTRIBUTING.md) | [Português](translations/CONTRIBUTING.pt-BR.md) | [Español](translations/CONTRIBUTING.es.md)

First off, thank you for considering contributing to KGet! It's people like you that make KGet such a great tool.

## Code of Conduct

This project and everyone participating in it is governed by our [Code of Conduct](CODE_OF_CONDUCT.md). By participating, you are expected to uphold this code. Please report unacceptable behavior to [davimf721@gmail.com](mailto:davimf721@gmail.com).

## How Can I Contribute?

### Reporting Bugs

Before creating bug reports, please check the existing issues as you might find out that you don't need to create one. When you are creating a bug report, please include as many details as possible:

* Use a clear and descriptive title
* Describe the exact steps which reproduce the problem
* Provide specific examples to demonstrate the steps
* Describe the behavior you observed after following the steps
* Explain which behavior you expected to see instead and why
* Include screenshots if possible
* Include the version of KGet you're using
* Include your operating system and version

### Suggesting Enhancements

If you have a suggestion for the project, we'd love to hear about it! Just follow these steps:

* Use a clear and descriptive title
* Provide a step-by-step description of the suggested enhancement
* Provide specific examples to demonstrate the steps
* Describe the current behavior and explain which behavior you expected to see instead
* Explain why this enhancement would be useful to most KGet users

### Pull Requests

* Fill in the required template
* Do not include issue numbers in the PR title
* Include screenshots and animated GIFs in your pull request whenever possible
* Follow the Rust styleguide
* Include thoughtfully-worded, well-structured tests
* Document new code
* End all files with a newline

## Development Process

1. Fork the repository
2. Clone your fork: `git clone https://github.com/your-username/KGet.git`
3. Create your feature branch: `git checkout -b feature/my-new-feature`
4. Make your changes
5. Run the tests: `cargo test`
6. Format your code: `cargo fmt`
7. Check with clippy: `cargo clippy`
8. Commit your changes: `git commit -am 'Add some feature'`
9. Push to the branch: `git push origin feature/my-new-feature`
10. Submit a pull request

## Testing

KGet has a comprehensive test suite that must pass before any PR is merged. The tests are designed to run quickly without making real network requests.

### Running Tests

Tests never open the configuration, history or saved passwords of your computer. `KGET_TEST`, which
`.cargo/config.toml` sets for everything cargo runs, makes KGet stop with a message instead. As a second
protection, set `KGET_CONFIG_DIR` to a temporary directory; `./run-tests.sh` does it for you.

```bash
export KGET_CONFIG_DIR="$(mktemp -d)"   # also needed to try a change with `cargo run`

# Run all tests
cargo test

# Run specific test suites
cargo test --test unit_tests       # Unit tests
cargo test --test cli_tests        # CLI integration tests
cargo test --test mock_server_tests # Mock HTTP server tests

# Run tests with output
cargo test -- --nocapture
```

### Test Categories

| Suite | Description | Network Required |
|-------|-------------|------------------|
| `unit_tests` | Core functionality (utils, config, validation) | No |
| `cli_tests` | CLI argument parsing and behavior | No |
| `mock_server_tests` | HTTP downloads using wiremock | No (localhost only) |

### Writing Tests

When contributing new features, please:
1. Add unit tests for new functions in `tests/unit_tests.rs`
2. Add CLI tests if new arguments are added in `tests/cli_tests.rs`
3. Use mock servers for any HTTP-related tests (see `tests/mock_server_tests.rs`)
4. Start `kget` only with `common::command()` (or `common::isolated()` for a script that starts it), and call
   `common::isolate()` in a test that uses the configuration or the history through the library
   (see `tests/common/mod.rs`)
5. Ensure all tests pass: `cargo test`

## Development with Docker (recommended for contributors)

We provide a `Dockerfile` and `docker-compose.yml` to make development reproducible across machines. The container contains the Rust toolchain and common development tools so contributors can build, test and run examples without installing dependencies on the host.

Basic workflow

```bash
# Build the dev image
docker build -t kget-dev .

# Start an interactive shell bound to the repository (Linux/macOS)
docker run --rm -it -v "$(pwd)":/work -w /work kget-dev bash

# Windows PowerShell
docker run --rm -it -v ${PWD}:/work -w /work kget-dev powershell
```

Run common commands without entering the container shell:

```bash
# Build
docker run --rm -v "$(pwd)":/work -w /work kget-dev cargo build

# Run tests
docker run --rm -v "$(pwd)":/work -w /work kget-dev cargo test

# Run the example that demonstrates library usage
docker run --rm -v "$(pwd)":/work -w /work kget-dev cargo run --example lib_usage
```

Using docker-compose

```bash
docker-compose up --build
```

Notes & tips

- The development image is aimed at CLI development, CI and testing. Running the GUI inside a container requires X11/Wayland or OS-specific GUI forwarding (not enabled by default).
- If you want to try the GUI from a container on Linux, forward X11 and build/run with the `gui` feature:

```bash
# Build image (optional: add feature build-arg if your Dockerfile supports it)
docker build -t kget-gui .

# Run with X11 forwarding (Linux)
docker run --rm -it \
    -e DISPLAY=$DISPLAY \
    -v /tmp/.X11-unix:/tmp/.X11-unix \
    -v "$(pwd)":/work -w /work kget-gui cargo run --features gui -- --gui
```

- Volume mount (`-v "$(pwd)":/work`) lets you edit files on the host and build/test inside the container so CI and contributors see consistent results.

## Disk space and `target/`

Builds take several GB, and every git worktree has its own `target/`. To see how
much is in use and choose what to delete (macOS/Linux):

```bash
./scripts/clean-space.sh --dry-run   # only list
./scripts/clean-space.sh             # list, then ask before deleting anything
```

Keep `target/` where Cargo puts it, inside the checkout. If the internal disk is
small, put the whole checkout on an external drive formatted as APFS (macOS) or
another native filesystem. Avoid exFAT: macOS adds `._*` files there, which can
break builds. `build-native-macos.sh` reads `target/release` directly, so it does
not work with `CARGO_TARGET_DIR` pointing elsewhere.

## Changelog entries

Do not edit `CHANGELOG.md` or the translated CHANGELOGs in a pull request. Add a
fragment instead: one file in `changelog.d/` named after the card or branch (for
example `changelog.d/kge-75.md`), with the entry in English, Portuguese and Spanish.
Each PR writes its own file, so changelog entries never conflict. The format is in
[changelog.d/README.md](changelog.d/README.md); check it with
`python3 scripts/changelog.py check` and see the result with
`python3 scripts/changelog.py preview`. CI runs the same check.

## Merging outside contributions (maintainers)

Add the person to `CONTRIBUTORS.md` (name, what they brought, PR number) and end their changelog
entry with the credit shown in [changelog.d/README.md](changelog.d/README.md). `./release.sh --dry-run`
warns about merged PRs that are missing from `CONTRIBUTORS.md`.

## Releasing (maintainers)

GitHub Actions builds and publishes every release. Nothing is compiled on your
machine, and Docker is not needed.

1. Open a PR that sets the new version in `Cargo.toml`, `crates/kget-ffi/Cargo.toml`, `Cargo.lock`,
   `macos-app/KGet/Info.plist`, `macos-app/ShareExtension/Info.plist`,
   `browser-extension/manifest.json`,
   and runs `python3 scripts/changelog.py assemble X.Y.Z` (add `--date YYYY-MM-DD` for a
   later day). It writes the fragments into the three CHANGELOGs as the `## [X.Y.Z]`
   section, which becomes the release notes, and deletes them. For a short intro under
   the heading, add a fragment with an `Intro` section first. `./release.sh --dry-run`
   refuses to release while fragments are waiting, and shows what `assemble` would write.
2. Merge it and wait for CI to pass on `main`.
3. On an up-to-date `main`, run `./release.sh --dry-run` to check everything, then
   `./release.sh`. It asks for confirmation and starts the Release workflow.
4. The workflow builds all platforms, creates the `vX.Y.Z` tag and the GitHub
   release, publishes to crates.io and updates the Homebrew tap.

Do not create or push the tag yourself: the workflow creates it only after every
build has passed. If crates.io or Homebrew fails after the release is out, use
"Re-run failed jobs" on that run.

To test a macOS build without publishing, use `./release.sh --local-build`.

## Styleguides

### Git Commit Messages

* Use the present tense ("Add feature" not "Added feature")
* Use the imperative mood ("Move cursor to..." not "Moves cursor to...")
* Limit the first line to 72 characters or less
* Reference issues and pull requests liberally after the first line
* Start the commit message with a plain-text type, for example `fix: resume after a dropped connection`. Do not use emoji:
    * `feat`: a new feature
    * `fix`: a bug fix
    * `docs`: documentation only
    * `perf`: better performance
    * `refactor`: code changes that do not change behavior
    * `test`: adding or fixing tests
    * `ci`: CI workflows
    * `build`: the build, packaging or dependencies
    * `chore`: other maintenance

### Rust Styleguide

* Use `cargo fmt` to format your code
* Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/)
* Use meaningful variable names
* Write documentation for public APIs
* Add tests for new functionality
* Keep functions small and focused
* Use error handling instead of panics
* Follow the standard library's naming conventions

### Documentation Styleguide

* Use [Markdown](https://daringfireball.net/projects/markdown/) for documentation
* Reference functions, classes, and modules in backticks
* Use section links when referring to other parts of the documentation
* Include code examples when possible
* Keep line length to a maximum of 80 characters
* Use descriptive link texts instead of "click here"

## Additional Notes

### Issue and Pull Request Labels

* `bug` - Something isn't working
* `enhancement` - New feature or request
* `documentation` - Improvements or additions to documentation
* `good first issue` - Good for newcomers
* `help wanted` - Extra attention is needed
* `question` - Further information is requested
* `invalid` - Something's wrong
* `wontfix` - This will not be worked on

## Recognition

When your pull request is merged, the maintainer adds your name and what you brought to
[CONTRIBUTORS.md](CONTRIBUTORS.md) and, if the change has a changelog entry, credits you there, so
the release notes show it too. You do not need to ask or do anything.

Thank you for contributing to KGet!
