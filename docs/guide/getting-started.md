# 快速开始

本文带你引入依赖，完成本机环境、能力与机型的第一次查询。

## 前置条件

支持 **macOS arm64** 和 **Linux arm64**。Swift 绑定面向 macOS arm64。其他平台和架构可以探测环境。尚未实现的组合会在能力矩阵中返回 `platform_not_supported`。Windows 没有实现。

本机需要：

- Rust 1.80 或更高
- Android CLI（`android`），或 cmdline-tools（`sdkmanager` / `avdmanager`，需要 Java 17 或更高版本）
- Android Emulator（`emulator`），以及宿主机硬件加速：macOS 的 Hypervisor.framework，或 Linux 上可读写的 `/dev/kvm`
- platform-tools（`adb`）

工具缺失时也可以创建 `Kit`。能力矩阵会给出原因和补救建议。SDK 根目录按 `KitConfig.sdk_root`、`ANDROID_HOME`、`ANDROID_SDK_ROOT` 的固定优先级选择，见[环境与路由](../development/explanation/environment.md)。

## 引入依赖

Rust 库通过 Git 仓库分发。Rust 依赖使用带 `v` 前缀的标签，形式是 `vMAJOR.MINOR.PATCH`：

```toml
[dependencies]
avdkit = { git = "https://github.com/palmcivet/avdkit.git", tag = "v0.1.0" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

要固定某次提交，把 `tag` 换成 `rev`。Swift 包使用不带 `v` 的版本标签，见 [Swift 绑定](swift.md)。

## 第一次查询

构造 `Kit` 后，环境、能力和机型都是短查询，直接返回结果：

```rust
use avdkit::{Kit, KitConfig};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let kit = Kit::new_async(KitConfig::default()).await?;

    let environment = kit.environment().await?;
    let capabilities = kit.capabilities().await?;
    let profiles = kit.profiles().await?;

    println!("{environment:?}");
    println!("{capabilities:?}");
    println!("{profiles:?}");
    Ok(())
}
```

工具齐全时，`devices_profiles` 为 `available`。默认实现是 `avdmanager`，返回完整机型目录和显示名。本机没有可用的 `avdmanager`、但 Android CLI 可用时，实现是 `android_cli`，返回六个预设档位。两个候选都不可用时，该能力为 `unavailable`，原因是 `tool_not_found` 或 `tool_not_ready`。返回类型与 Swift 绑定共用同一套可序列化的 `model`。

安装、启动、停止、删除和快照返回 `Operation`。创建、编辑、迁移和克隆先编译 `Plan`，确认后再执行。

## 下一步

- 理解能力、策略和三种操作形态：[核心概念](concepts.md)
- 查询与管理 SDK 包：[SDK 包](packages.md)
- 列出已有设备：[设备与机型](devices.md)
- 创建、编辑、迁移和克隆：[组合计划](plans.md)
- 启动、停止与快照：[运行时](runtime.md)
- 在 Swift 应用中接入：[Swift 绑定](swift.md)
