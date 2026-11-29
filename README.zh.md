<h1>avdkit</h1>

[English](README.md) | [简体中文](README.zh.md)

- [功能特性](#功能特性)
- [快速开始](#快速开始)
    - [Rust](#rust)
    - [Swift](#swift)

> Android 虚拟设备（AVD）生命周期管理库，提供 Rust 接口与 Swift 绑定。

`avdkit` 不是官方命令行工具的参数转发器。在调用底层工具之前，它先通过结构化数据回答本机有哪些工具和路径、当前操作能否执行、缺失哪些条件并给出补救建议；对单个工具无法独立完成的操作（创建、编辑、迁移、克隆），则编译为多步计划，统一完成预检、原子文件事务、进程执行与失败回滚。

## 功能特性

- **两代工具链统一路由**：兼容 Android CLI（`android`）与 `cmdline-tools`（`sdkmanager` / `avdmanager`），结合 `emulator`、`adb` 与 AVD 文件原语，按工具可用性与偏好自动选择实现。
- **调用前能力可查询**：`capabilities()` 返回完整能力矩阵，不可用项携带稳定原因码（`ReasonCode`）与补救建议（`Remedy`）。
- **原子计划与崩溃恢复**：多步操作编译为可序列化的 `Plan`，支持自定义步骤、文件备份与失败补偿，异常中断后可通过持久日志恢复。
- **稳定的错误、事件与三态字段**：屏蔽底层工具退出码为 0 的静默失败与文本表格错位，长任务返回可观察进度、可取消进程组的 `Operation`，可选字段通过 `Field<T>` 显式区分缺失原因。
- **策略中立**：是否隐式安装镜像、是否开放包管理、是否自动接受 SDK 许可、是否允许改写 AVD 文件，均由调用方通过 `Policy` 控制。
- **Rust 与 Swift 同构**：Rust 门面 `Kit` 与 Swift 6 绑定共享同一套 `model` 契约，Swift `Task` 取消直接桥接到 Rust 子进程组清理。

## 快速开始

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
