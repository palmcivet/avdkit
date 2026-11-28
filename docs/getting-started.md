# 快速开始

本文带你引入 `avdkit` crate，完成本机环境、能力和预设机型的第一次查询。概念和架构见[概念](guide/concepts.md)与[架构](explanation/architecture.md)。

## 前置条件

当前可执行的领域操作只覆盖 **macOS arm64**。Linux 可以编译、探测环境并返回能力矩阵，但领域能力会包含 `platform_not_supported`。不支持 Windows。

本机需要：

- Rust 1.80 或更高
- Android CLI（`android`）或 `cmdline-tools`（`sdkmanager` / `avdmanager`，需本机安装 Java 17 或更高版本）
- Android Emulator（`emulator`）
- platform-tools（`adb`）

SDK 根目录按 `KitConfig.sdk_root`、`ANDROID_HOME`、`ANDROID_SDK_ROOT` 的固定优先级选择，详见[环境与路由](explanation/environment.md)。

测试与实验只能创建带测试前缀的 AVD。前缀由品牌常量派生，当前为 `avdkit_test_`。不要用本库操作没有该前缀的设备，除非你明确知道自己在管理真实环境。

## 引入依赖

Rust 调用方只依赖包 `avdkit`（位于仓库 `crates/core`）。正式名称确定前不发布到 crates.io，通过 Git 或路径依赖引入：

```toml
[dependencies]
avdkit = { git = "https://github.com/<owner>/<repo>", package = "avdkit" }
```

在仓库根目录可以编译并运行全部单元测试：

```sh
cargo test --workspace
```

Swift 绑定需要构建 XCFramework，见 [Swift](guide/swift.md)。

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

- 理解能力、策略和三种操作形态：[概念](guide/concepts.md)
- 查询与管理 SDK 包：[SDK 包](guide/packages.md)
- 列出已有设备：[设备](guide/devices.md)
- 创建、启动、停止与快照：[组合计划](guide/plans.md)、[运行时](guide/runtime.md)
- 在 Swift 应用中接入：[Swift](guide/swift.md)
