# avdkit

[English](README.md) | [简体中文](README.zh.md)

[![Test](https://img.shields.io/github/actions/workflow/status/palmcivet/avdkit/test.yml?branch=main&label=Test&style=flat-square)](https://github.com/palmcivet/avdkit/actions/workflows/test.yml)
[![Docs](https://img.shields.io/badge/docs-website-3eaf7c?style=flat-square)](https://palmcivet.github.io/avdkit/)
[![Rust](https://img.shields.io/badge/Rust-1.80%2B-DEA584?logo=rust&logoColor=black&style=flat-square)](https://www.rust-lang.org/)
[![Swift](https://img.shields.io/badge/Swift-6-F05138?logo=swift&logoColor=white&style=flat-square)](https://www.swift.org/)

A programmable Android Virtual Device (AVD) lifecycle library for Rust, with Swift bindings. It wraps the official Android CLI tools into a queryable, rollback-capable, reliable interface. Callers can query host capabilities before a call, and a failed run can roll back. Coverage includes SDK package management, device creation and editing, boot-ready startup, shutdown, and snapshots.

## Features

- **One route for official tools.** Compatible with the Android CLI (`android`) and cmdline-tools (`sdkmanager` / `avdmanager`), together with `emulator`, `adb`, and AVD files. The implementation is chosen from the local environment and preference.
- **Host capabilities and gaps in one view.** `capabilities()` lists whether each capability is available now. An unavailable entry gives the reason and suggests a command or operation to run next.
- **Plans and rollback.** Create, edit, move, and duplicate are compiled into a serializable `Plan` first. Files are backed up before they are rewritten, compensation runs after a failure, and an interrupted process can be recovered from the persistent log.
- **State and cancellation.** Checks the real state on disk and in processes: an exit code of 0 still returns failure when the operation failed, and a misaligned table still defers to disk and process state. Long tasks return an `Operation`, with progress events and process-group cancellation and cleanup.
- **Policy-neutral.** Whether to install images implicitly, expose explicit package management, accept SDK licenses automatically, or rewrite AVD files is decided by `Policy`.
- **One model for Rust and Swift.** Rust and Swift 6 share a serializable `model`, stable error codes, and a tri-state `Field<T>`. Swift `Task` cancellation is forwarded to the process group.

## Supported hosts

**macOS arm64** and **Linux arm64** are supported. Combinations that are not yet implemented return `platform_not_supported` in the capability matrix.

Running an AVD needs a local Android CLI, or cmdline-tools (Java 17 or newer), plus `emulator` and `adb`. Starting the emulator needs host hardware acceleration: Hypervisor.framework on macOS, or a readable and writable `/dev/kvm` on Linux. `Kit` can still be created when tools are missing; the capability matrix gives the reason and a remedy.

Rust 1.80 or newer. The library is distributed from the Git repository and is not yet published to crates.io.

## Install

Rust dependencies use a `v`-prefixed tag, `vMAJOR.MINOR.PATCH`:

```toml
[dependencies]
avdkit = { git = "https://github.com/palmcivet/avdkit.git", tag = "v0.1.0" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

To pin a commit, replace `tag` with `rev`.

The Swift package uses a version tag without the `v` prefix, for macOS 13 and later on Apple Silicon. The module name is `Avdkit`:

```swift
// Package.swift
.package(url: "https://github.com/palmcivet/avdkit.git", from: "0.1.0")
```

```swift
import Avdkit

let kit = try Kit(config: defaultKitConfig())
let devices = try await kit.listDevices()
```

For more, see [Swift bindings](docs/guide/swift.md).

## Example

Short queries return a result directly. Install, start, stop, delete, and snapshot return an `Operation`. After the call, read events, cancel, and wait for the single final result. Start finishes once the emulator meets the boot conditions.

```rust
use avdkit::{AvdId, Kit, KitConfig, StartOptions};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let kit = Kit::new_async(KitConfig::default()).await?;

    let devices = kit.list_devices().await?;
    println!("{devices:?}");

    let id = AvdId::new("avdkit_test_phone")?;
    let mut operation = kit.start(id, StartOptions::default());
    while let Some(event) = operation.next_event().await {
        println!("{event:?}");
    }
    let started = operation.result().await?;
    println!("{started:?}");

    Ok(())
}
```

For an operation with side effects, check `capabilities()` first. When the target capability is unavailable, read the reason code and the remedy. Create, edit, move, and duplicate compile a `Plan` first, then execute it after you confirm. For more, see the [guide](https://palmcivet.github.io/avdkit/guide/getting-started).
