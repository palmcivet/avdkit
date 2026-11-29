<h1>avdkit</h1>

[English](README.md) | [简体中文](README.zh.md)

- [Features](#features)
- [Getting Started](#getting-started)
    - [Rust](#rust)
    - [Swift](#swift)

> Programmable Android Virtual Device (AVD) lifecycle management library for Rust with Swift bindings.

`avdkit` is not a thin argument forwarder around official command-line tools. Before invoking any underlying binary, it answers with structured data what tools and paths exist on the host, whether an operation can run right now, what is missing, and how to remedy it. Operations that no single tool can complete on its own—such as creating, editing, moving, or duplicating a device—are compiled into multi-step plans with unified preflight checks, atomic file transactions, process execution, and rollback on failure.

## Features

- **Unified routing across two generations of official tools**: Compatible with both Android CLI (`android`) and `cmdline-tools` (`sdkmanager` / `avdmanager`), combined with `emulator`, `adb`, and direct AVD file primitives, automatically selecting implementations based on availability and preference.
- **Upfront capability queries**: `capabilities()` returns the complete capability matrix; unavailable items carry stable reason codes (`ReasonCode`) and actionable remedies (`Remedy`).
- **Atomic plans and crash recovery**: Multi-step operations compile into serializable `Plan` values supporting custom caller steps, file backups, and failure compensation, with persistent plan logs for recovery after unexpected termination.
- **Stable errors, events, and tri-state fields**: Shields callers from silent exit-code-0 failures and misaligned text tables in underlying tools. Long-running tasks return an observable `Operation` with progress events and process-group cancellation, while optional fields use `Field<T>` to explicitly distinguish missing reasons.
- **Policy-neutral**: Implicit system image installation, explicit package management, automatic SDK license acceptance, and AVD file mutations are all governed by caller-configured `Policy` rules.
- **Isomorphic Rust and Swift surfaces**: The Rust `Kit` facade and Swift 6 bindings share the exact same `model` contract, bridging Swift `Task` cancellation directly to Rust child process-group cleanup.

## Getting Started

### Rust

```toml
[dependencies]
avdkit = { git = "https://github.com/palmcivet/avdkit.git", package = "avdkit" }
```

```rust
use avdkit::{Kit, KitConfig};

let kit = Kit::new_async(KitConfig::default()).await?;
let capabilities = kit.capabilities().await?;
let devices = kit.list_devices().await?;
```

### Swift

```swift
// Package.swift
.package(url: "https://github.com/palmcivet/avdkit.git", from: "0.1.0")
```

```swift
import Avdkit

let kit = try Kit(config: defaultKitConfig())
let capabilities = try await kit.capabilities()
let devices = try await kit.listDevices()
```
