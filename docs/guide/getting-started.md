# 快速开始

本文带你引入 `avdkit` crate，完成本机环境、能力和预设机型的第一次查询。概念和架构见[概念](concepts.md)与[架构](../explanation/architecture.md)。

## 前置条件

受支持的运行平台为 **macOS arm64** 与 **Linux arm64**（Swift 绑定面向 macOS arm64）；其他平台或架构（如 `x86_64`）可以编译并执行环境探测，领域能力返回 `platform_not_supported`。不支持 Windows。

本机需要：

- Rust 1.80 或更高
- Android CLI（`android`）或 `cmdline-tools`（`sdkmanager` / `avdmanager`，需本机安装 Java 17 或更高版本）
- Android Emulator（`emulator`）与宿主机硬件虚拟化加速（macOS `Hypervisor.framework` 或 Linux 可读写的 `/dev/kvm`）
- platform-tools（`adb`）

SDK 根目录按 `KitConfig.sdk_root`、`ANDROID_HOME`、`ANDROID_SDK_ROOT` 的固定优先级选择，详见[环境与路由](../explanation/environment.md)。

## 引入依赖

Rust 项目直接通过 GitHub 仓库链接引入 `avdkit` 包（可通过 `tag` 或 `rev` 固定版本）：

```toml
[dependencies]
avdkit = { git = "https://github.com/palmcivet/avdkit.git", package = "avdkit" }
```

Swift 项目通过 Swift Package Manager 引入同一仓库，见 [Swift 绑定](swift.md)。

## 第一次查询

构造 `Kit` 并查询本机环境、能力与预设机型：

```rust
use avdkit::{Kit, KitConfig};

let kit = Kit::new_async(KitConfig::default()).await?;

let environment = kit.environment().await?;
let capabilities = kit.capabilities().await?;
let profiles = kit.profiles().await?;
```

成功时，`devices_profiles` 的能力状态为 `available`，默认优先使用 `avdmanager`（返回完整机型目录与显示名），未安装时回退到 `android_cli`（返回六个预设档位）。两套工具均不可用时，该能力为 `unavailable`，原因包含 `tool_not_found` 或 `tool_not_ready`，而不是 `not_implemented`。所有返回类型与 Swift 绑定共用同一套可序列化的 `model` 契约。

## 下一步

- 理解能力、策略和三种操作形态：[概念](concepts.md)
- 查询与管理 SDK 包：[SDK 包](packages.md)
- 列出已有设备：[设备](devices.md)
- 创建、启动、停止与快照：[组合计划](plans.md)、[运行时](runtime.md)
- 在 Swift 应用中接入：[Swift](swift.md)
