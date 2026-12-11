# CONTRIBUTING

This document covers repository layout, the development workflow, architecture and naming constraints, and testing conventions.

## Requirements

- **Rust**: 1.80 or later (workspace MSRV is `1.80`)
- **Swift bindings**: macOS arm64, Xcode 16+ (Swift 6.0 toolchain)
- **On-host integration tests (optional)**: Android SDK (including `emulator`, `platform-tools`, the `android` CLI or `cmdline-tools` + Java 17+, and at least one system image matching the host ABI)

## Repository layout

```text
crates/
  model/      Public data contract: types, error codes, capability IDs, plans, and events (zero I/O; no dependency on other workspace crates)
  platform/   Platform boundary: the only crate allowed to use cfg(target_os)
  process/    Subprocess runner: environment injection, streaming output, timeouts, and process-group cleanup
  avdfs/      AVD file primitives: order-preserving .ini / config.ini I/O and snapshot directory scanning
  drivers/    Official tool drivers: command construction and output parsing for android, sdkmanager, avdmanager, emulator, and adb
  env/        Host and SDK environment probing; produces an immutable EnvironmentSnapshot
  core/       Public Rust package `avdkit`: Kit facade, capability routing, preflight, plans, and the runtime executor
  ffi/        UniFFI export layer (`avdkit-ffi`)
docs/         VitePress documentation site
fixtures/     Test fixtures
swift/        Swift package (`Avdkit`), handwritten concurrency/cancellation adapter, and bindgen
```

Dependencies must flow strictly downward. Reverse edges and cross-layer coupling are forbidden:

```text
ffi → core → env / drivers / avdfs / process / platform → model
```

## Build and test

- Local development only needs to verify **macOS arm64**
- Linux arm64/x86_64 (including MSRV 1.80 and unsupported-architecture fallback behavior) is covered by GitHub Actions on pushes to `main` and on pull requests

### Rust unit tests and static checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### Swift bindings and cancellation chain

```sh
./swift/Scripts/build.sh
```

This script builds `swift/Bindgen`, generates the Swift bindings and an `AvdkitFFI.xcframework` that contains only the `aarch64-apple-darwin` slice, then runs the Swift package tests and subprocess-cancellation integration checks.

When `DEVELOPER_DIR` is unset, `swift/Scripts/_xcode.sh` selects the newest local Xcode whose Swift toolchain is at least 6.0.

### Documentation site preview and build

Preview and build from `docs/`. Use Node.js 22 and pnpm 9, the same versions **Publish** installs. `base` in `docs/.vitepress/config.mts` is `/avdkit/`, and the local URLs include that prefix.

```sh
cd docs
pnpm install
pnpm dev
pnpm build
```

## Releases

### Distribution

The same repository serves Rust and Swift consumers through two non-conflicting sets of Git refs:

- Rust:
    - Versioned via Cargo `git` dependencies
    - Source tags with a `v` prefix, **`vMAJOR.MINOR.PATCH`** (for example `v0.1.0`), pointing at commits on `main`
- Swift:
    - Versioned via Swift Package Manager
    - Unprefixed semver tags, **`MAJOR.MINOR.PATCH`** (for example `0.1.0`), pointing at the dedicated `release/swift` branch
    - `release/swift` contains only `LICENSE`, `Package.swift`, `Sources/Avdkit/Generated.swift`, and `Sources/Avdkit/Operation+AsyncSequence.swift`—no Rust sources
    - Prebuilt binaries ship on the GitHub Release of the same name; the release version matches the Swift package version

### Publishing

Do not create or push version tags by hand. Manually trigger **Release** (`.github/workflows/release.yml`) from the GitHub Actions UI and supply `MAJOR.MINOR.PATCH` (for example `0.1.0`).

The workflow checks out the current tip of `main` and runs:

```sh
swift/Scripts/release.sh "$VERSION" --publish
```

`--publish` creates and pushes two annotated tags, then publishes the Swift package. Existing tags with the same names are refused rather than overwritten. The script mainly does the following:

1. Point `v<version>` at the checked-out `main` commit for Cargo `git` dependency pinning
2. Point `<version>` at the slim package commit on `release/swift`
3. Create the `<version>` GitHub Release with `gh release create`, uploading `AvdkitFFI.xcframework.zip` and its `.sha256`
4. Re-download the archive from that Release to verify the SHA-256, then run `swift package resolve` and `swift build` against the published tag in a temporary directory

You can dry-run the same version locally before publishing. A dry run creates and pushes no tags. On development branches, `swift/Package.swift` continues to point at the local XCFramework.

```sh
./swift/Scripts/release.sh 0.1.0
```

## Documentation

`docs/` is for library users and library developers. It does not record repository housekeeping, schedules, or transitional development notes.

Whenever you finish a feature or fix a behavioral discrepancy, update `docs/` in the same change. Put behavioral explanation in the docs instead of long comments in code.

Update the page for that audience. One page covers one job:

- `guide/` — how to use the library
- `reference/` — stable contracts. If a serializable shape in `model` changes, update the golden tests and this section together
- `development/` — development notes
    - `explanation/` — why the design is this way
    - `internals/` — what the implementation does, so a new maintainer can follow the behavior
    - `findings/` — observed behavior of official tools. Record reproducible facts only. Do not mix in library design decisions

When writing:

- Check the code first. Do not describe behavior the code does not have
- Use ordinary technical terms, plus public types and command names. Do not coin terms
- Do not keep an index of source paths and private functions. Naming what a crate is responsible for is fine
- Prefer short sentences over long paragraphs, and do not paste large blocks of code

Headings:

- Each page has one title
- Second-level headings are the main parts of the page. Third-level headings are topics inside a part. Use a fourth level only when a topic still splits. Do not go deeper than that
- A heading has at least two child headings, or none. If it would have only one child, fold that child into the parent
