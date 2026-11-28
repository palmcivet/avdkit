- [设计目标](#设计目标)
- [设计原则](#设计原则)
- [工作流](#工作流)
- [命名](#命名)
- [约束](#约束)
- [实验验证](#实验验证)

## 设计目标

- 一套操作原语，兼容两代工具：Android CLI（`android`）与 `cmdline-tools`（`sdkmanager` / `avdmanager`），加上两边共用的 `emulator`、`adb`。
- 调用前可查询能力：本机能做什么、缺什么、影响哪些操作、怎么补上，都以结构化数据返回。
- 组合操作：单个工具做不到的操作，编译成多步计划统一预检、执行，失败时可补偿。
- 结果可靠：错误码和事件是稳定的，不把底层工具的不一致（例如 `android` 出错时退出码为 0）暴露给调用方。
- 策略中立：是否安装依赖、是否接受许可协议、是否允许文件级操作，都由调用方配置，库内不写死产品策略。

非目标：

- 构建、APK 安装、UI 自动化（Android CLI 的 `run`、`install`、`layout`、`screen` 等）。
- 通用的 adb 设备交互。已有 [adbkit](https://github.com/DeviceFarmer/adbkit)、[adam](https://github.com/Malinskiy/adam)、[dadb](https://github.com/mobile-dev-inc/dadb) 等库；只用 adb 完成生命周期需要的查询。
- 已废弃的 `tools/bin`（但会探测并提示过时）。
- 替代官方工具：调用官方工具完成下载与安装，不自己实现 SDK 仓库协议。

## 设计原则

- 设计阶段考虑全部平台、工具和出口，把扩展点留在类型和接口上，避免以后为扩展而重构。
- 实施阶段只做能跑通需求的最小闭环。能用预设值解决的先用预设值，自定义能力放到后续阶段。例如：
    - 创建设备时，硬件配置先用档位的默认值；自定义屏幕、内存、CPU 后续支持。
    - 策略先固定为默认值；由调用方配置后续支持。
    - 工具偏好表先固定；由调用方覆盖后续支持。
- 预设值也要经过和自定义值相同的代码路径：公开类型里保留字段，实现先只接受预设值，传入其他值时返回 `capability_unavailable`，原因是 `not_implemented`。这样放开自定义时不需要改公开类型。

## 工作流

1. 拆出独立的需求，逐项实施
2. 编写代码时不更新文档，使用独立的会话来审核代码并更新文档
3. 每项需求完成后，更新 `docs/` 中对应的主题页，描述现状和设计原则，尽量避免大段引用代码
4. 实测得到的工具行为写入 `docs/findings/`，只记录事实，不写设计决定

## 命名

品牌名（`avdkit`）只出现在下列位置：

- 各 crate `Cargo.toml` 中的包名（`avdkit`、`avdkit-model` 等）
- Swift 包名与模块名（`Package.swift` 与 UniFFI 配置）
- `model` crate 中唯一的品牌常量
- `README.md` 与文档

其他地方一律中性命名：

- 目录名：`crates/model`、`crates/core` 等
- 代码中的模块路径：在 `Cargo.toml` 中用依赖重命名，代码里写 `use model::...`

    ```rs
    model = { package = "avdkit-model", path = "../model" }
    ```

- 公开类型名、错误码、原因码、事件名、JSON 字段名、JSON-RPC 方法名
- 文件内容（锁文件、计划日志、ini 改写）
- 环境变量前缀（`AVDKIT_`）、测试 AVD 前缀、库自己的数据目录、锁文件名都由它在运行时派生，代码里不写字面量

## 约束

- 平台：先实现 macOS arm64 + Swift 绑定，但保留多平台和多种 CPU 架构的扩展性
    - 平台差异只写在 `platform` crate，其他 crate 不写 `cfg(target_os)`
    - 不写死 ABI，主机 ABI 在运行时探测
    - 未实现的平台必须能编译、能运行，能力矩阵返回 `platform_not_supported`。
    - CI 在 macOS 和 Linux 上编译并运行单元测试。不支持 Windows，不为它增加兼容代码。
- 公开 API 文档与错误体积
    - `core` 与 `model` 开启 `#![deny(missing_docs)]`
    - 公开 `Error` 结构体保持在 128 字节以内（大诊断信息装箱）
- 公开类型集中在 `model` crate，保持可序列化；各种出口（FFI、JSON-RPC）共用这套类型。

## 实验验证

> 安全红线：所有测试与实验**只能**创建和操作带 `avdkit_test_` 前缀的 AVD，严禁读取或改动本机不带该前缀的真实设备；测试创建的目录与进程必须在结束时清理。

:::danger

使用本机 Android 工具链运行 macOS arm64 端到端集成测试：

```sh
AVDKIT_INTEGRATION=1 cargo test -p avdkit --test macos_arm64_integration -- --nocapture
```

使用隔离的容器验证 `cmdline-tools`（`avdmanager` / `sdkmanager`）：

```sh
AVDKIT_CMDLINE_INTEGRATION=1 cargo test -p avdkit --test macos_arm64_integration cmdline_tools_container_integration -- --nocapture
```
