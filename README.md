# avdkit

[English](README.md) | [简体中文](README.zh.md)

[![Test](https://github.com/palmcivet/avdkit/actions/workflows/test.yml/badge.svg)](https://github.com/palmcivet/avdkit/actions/workflows/test.yml)

Programmable Android Virtual Device (AVD) lifecycle management library for Rust with Swift bindings. Unify official Android CLI tools into one queryable, rollback-safe, reliable AVD lifecycle API, covering scenarios such as SDK package management, device creation and editing, boot-verified startup, shutdown, and snapshots.

## Features

- **One route for official tools.** Supports both Android CLI (`android`) and `cmdline-tools` (`sdkmanager` / `avdmanager`) alongside `emulator`, `adb`, and direct AVD files, routing automatically by availability and preference.
- **Host capabilities and gaps in one view.** `capabilities()` lists whether each capability is available now. An unavailable entry includes why, and a command or operation to run next.
- **Plans with rollback and recovery.** Create, edit, move, and duplicate compile into serializable `Plan` values with file backups, failure compensation, and persistent logs for crash recovery.
- **Verified results, clean cancellation.** Verifies disk and process state rather than trusting exit-code-0 failures or text tables; long tasks return an `Operation` with progress events and process-group cancellation.
- **Side effects follow configuration.** Implicit image installs, explicit package operations, SDK license acceptance, and AVD file mutations are all controlled through `Policy`—no hardcoded product decisions.
- **One contract for Rust and Swift.** The Rust facade and Swift 6 bindings share the same serializable `model`, stable error codes, and tri-state `Field<T>`, bridging Swift `Task` cancellation directly to child process groups.

## Supported hosts

Device operations currently run on **macOS arm64** and **Linux arm64**. Other platforms and architectures can still probe the environment; combinations that are not implemented return `platform_not_supported` in the capability matrix. Windows is not implemented.

Running an AVD needs the Android CLI or cmdline-tools (Java 17 or newer), plus `emulator` and `adb`. Starting the emulator needs host acceleration: Hypervisor.framework on macOS, or a readable and writable `/dev/kvm` on Linux. `Kit` can still be created when tools are missing; the capability matrix reports the reason and a remedy.

Rust 1.80 or newer. The library is distributed from the Git repository and is not published to crates.io.

## Install

Rust dependencies use a `v`-prefixed tag, `vMAJOR.MINOR.PATCH`:

```toml
[dependencies]
avdkit = { git = "https://github.com/palmcivet/avdkit.git", tag = "v0.1.0" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

To pin a commit, replace `tag` with `rev`.

The Swift package uses an unprefixed version tag, for macOS 13 or later on Apple Silicon. The module name is `Avdkit`:

```swift
// Package.swift
.package(url: "https://github.com/palmcivet/avdkit.git", from: "0.1.0")
```

```swift
import Avdkit

let kit = try Kit(config: defaultKitConfig())
let devices = try await kit.listDevices()
```

Bindings, cancellation, and error codes are described in [Swift](docs/guide/swift.md).

## Example

Short queries return a value. Install, start, stop, delete, and snapshot return an `Operation`: read events, cancel, and wait for the single final result. Start finishes when the emulator meets the boot conditions.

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

Check `capabilities()` before an operation with side effects. When the capability is unavailable, read the reason code and the remedy. Create, edit, move, and duplicate compile a `Plan` first, then execute it. See [Concepts](docs/guide/concepts.md) and [Plans](docs/guide/plans.md).

## Documentation

The guides below are in Chinese.

- [Getting started](docs/guide/getting-started.md)
- [Concepts](docs/guide/concepts.md): capabilities, policy, and the query, `Operation`, and `Plan` shapes
- [SDK packages](docs/guide/packages.md), [Devices](docs/guide/devices.md), [Runtime](docs/guide/runtime.md)
- [Error codes](docs/reference/errors.md), [Capability matrix](docs/reference/capabilities.md)
- [Contributing](CONTRIBUTING.md)

License: MIT OR Apache-2.0.
