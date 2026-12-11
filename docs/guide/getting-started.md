# 快速开始

本文说明怎么引入库，并完成第一次查询。

## 前置条件

支持 macOS arm64 和 Linux arm64。Swift 绑定面向 macOS arm64。其他平台和架构仍能探测环境。尚未实现的组合在能力里返回 `platform_not_supported`。Windows 暂无实现。

本机需要：

- Rust 1.80 或更高
- `android`，或 `sdkmanager` / `avdmanager`（Java 17 或更高）
- `emulator`，以及硬件加速：macOS 的 Hypervisor.framework，或 Linux 上可读写的 `/dev/kvm`
- `adb`

工具缺失时也可以创建 `Kit`。能力会给出原因和补救。SDK 根目录的选择顺序见 [环境与路由](../development/explanation/environment.md#sdk-root)。

## 引入依赖

Rust 库通过 Git 标签分发。标签带 `v` 前缀，形式是 `vMAJOR.MINOR.PATCH`。

```toml
[dependencies]
avdkit = { git = "https://github.com/palmcivet/avdkit.git", tag = "v0.1.0" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

要固定某次提交，把 `tag` 换成 `rev`。Swift 包的标签不带 `v`，见 [Swift 绑定](swift.md)。

## 第一次查询

构造 `Kit` 之后，环境、能力和机型直接返回结果。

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

`profiles()` 列出的是机型，不是已经创建的设备。
看 `capabilities()` 里的 `devices_profiles`：

- 实现名是 `avdmanager`：`profiles()` 返回 `avdmanager` 的完整机型目录，每条有显示名。
- 实现名是 `android_cli`：`avdmanager` 不能用，所以改用 `android`。这时只有六个固定档位，没有显示名。档位是 `small_phone`、`medium_phone`、`medium_tablet`、`small_desktop`、`medium_desktop`、`large_desktop`。
- 状态是 `unavailable`：这两个工具都不能用，调用 `profiles()` 会失败。找不到程序时，原因码是 `tool_not_found`。程序在但还不能跑时，原因码是 `tool_not_ready`。例如 `avdmanager` 已安装，但没有 Java 17。

两种成功结果的字段差异见 [设备与机型](devices.md)。

安装、启动、停止、删除和快照返回 `Operation`。创建、编辑、迁移和克隆先编译 `Plan`，再执行。

## 下一步

- 能力、策略和三种调用：[核心概念](concepts.md)
- SDK 包：[SDK 包](packages.md)
- 已有设备：[设备与机型](devices.md)
- 创建、编辑、迁移和克隆：[组合计划](plans.md)
- 启动、停止和快照：[运行时](runtime.md)
- Swift：[Swift 绑定](swift.md)
