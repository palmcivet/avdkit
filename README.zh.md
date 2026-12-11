# avdkit

[English](README.md) | [简体中文](README.zh.md)

[![Test](https://img.shields.io/github/actions/workflow/status/palmcivet/avdkit/test.yml?branch=main&label=Test&style=flat-square)](https://github.com/palmcivet/avdkit/actions/workflows/test.yml)
[![Docs](https://img.shields.io/badge/docs-website-3eaf7c?style=flat-square)](https://palmcivet.github.io/avdkit/)
[![Rust](https://img.shields.io/badge/Rust-1.80%2B-DEA584?logo=rust&logoColor=black&style=flat-square)](https://www.rust-lang.org/)
[![Swift](https://img.shields.io/badge/Swift-6-F05138?logo=swift&logoColor=white&style=flat-square)](https://www.swift.org/)

可编程的 Android 虚拟设备（AVD）生命周期管理库，面向 Rust，并提供 Swift 绑定。把 Android 官方 CLI 工具封装成一套可查询、可回滚、可信赖的接口。调用前可以查询本机能力，执行失败支持回滚，覆盖 SDK 包管理、设备创建与修改、启动就绪、停止和快照等场景。

## 功能

- **统一路由官方工具。** 兼容 Android CLI（`android`）和 cmdline-tools（`sdkmanager` / `avdmanager`）。结合 `emulator`、`adb` 与 AVD 文件。按本机环境和偏好选择实现。
- **看清本机能力与缺口。** `capabilities()` 列出各项能力当前是否可用。不可用则给出原因，同时建议下一步可以执行的命令或操作。
- **计划与回滚。** 创建、编辑、迁移和克隆先编译成可序列化的 `Plan`。改写文件前自动备份，失败后执行补偿，进程异常中断后，可以按持久日志恢复。
- **状态与取消。** 核对磁盘与进程的真实状态：退出码为 0 但操作失败时，仍返回失败；表格错位时，仍以磁盘和进程的状态为准。长任务返回 `Operation`，支持进度事件与进程组级取消清理。
- **策略中立。**  是否隐式安装镜像、是否开放显式包管理、是否自动接受 SDK 许可、是否改写 AVD 文件，都由 `Policy` 决定。
- **Rust 与 Swift 共用模型。** Rust 和 Swift 6 共用可序列化的 `model`、稳定的错误码和三态 `Field<T>`。Swift 的 `Task` 取消会传到进程组。

## 支持范围

支持 **macOS arm64** 和 **Linux arm64**。尚未实现的组合会在能力矩阵中返回 `platform_not_supported`。

运行 AVD 需要本机的 Android CLI，或 cmdline-tools（需要 Java 17 或更高版本），以及 `emulator` 和 `adb`。启动模拟器需要宿主机硬件加速：macOS 的 Hypervisor.framework，或 Linux 上可读写的 `/dev/kvm`。工具缺失时也可以创建 `Kit`，能力矩阵会给出原因和补救建议。

Rust 1.80 或更高。库通过 Git 仓库分发，尚未发布到 crates.io。

## 安装

Rust 依赖使用带 `v` 前缀的标签，形式是 `vMAJOR.MINOR.PATCH`：

```toml
[dependencies]
avdkit = { git = "https://github.com/palmcivet/avdkit.git", tag = "v0.1.0" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

要固定某次提交，把 `tag` 换成 `rev`。

Swift 包使用不带 `v` 的版本标签，面向 macOS 13 及以上的 Apple Silicon。模块名是 `Avdkit`：

```swift
// Package.swift
.package(url: "https://github.com/palmcivet/avdkit.git", from: "0.1.0")
```

```swift
import Avdkit

let kit = try Kit(config: defaultKitConfig())
let devices = try await kit.listDevices()
```

更多用法见 [Swift 绑定](docs/guide/swift.md)。

## 示例

短查询直接返回结果。安装、启动、停止、删除和快照返回 `Operation`，调用后可以读事件、取消，并等待唯一的最终结果。启动会在模拟器满足开机条件后结束。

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

有副作用的操作先看 `capabilities()`。目标能力不可用时，读取原因码和补救建议。创建、编辑、迁移和克隆先编译 `Plan`，确认后再执行。更多用法见 [使用指南](https://palmcivet.github.io/avdkit/guide/getting-started)。
