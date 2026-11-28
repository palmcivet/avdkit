# avdkit

avdkit 把 Android 虚拟设备的生命周期做成可编程接口。它不是 Android CLI 的参数转发器：调用官方工具之前，先用结构化数据回答本机能做什么、缺什么、调用方是否允许相应副作用。

单个官方工具完不成的操作会编译成多步计划，统一预检、执行和失败补偿。库自己的错误码和事件保持稳定，不把底层工具的不一致（例如 `android` 失败时仍返回退出码 0）暴露给调用方。

## 出口

同一套 `model` 类型出现在两个出口：

- Rust：依赖包 `avdkit`，入口是 `Kit`
- Swift：UniFFI 绑定，加上手写的异步与取消适配

## 当前能做什么

在 macOS arm64 上，公开出口已经贯通两代官方工具链（Android CLI `android` 与 `cmdline-tools` 的 `sdkmanager` / `avdmanager`）：

- 环境探测（含 Java 17+ / `JAVA_HOME` 可用性探测）、能力查询（含结构化原因与可执行补救 `Remedy`）与刷新
- 策略与配置（`Policy`、`ToolPreference`、`Timeouts`、`backup_dir`）
- SDK 包列表（已安装与远程可安装）、安装、移除与更新（支持 `android_cli` 与 `sdkmanager`）
- 机型目录查询（优先通过 `avdmanager` 返回完整机型目录与显示名，未安装时回退到 Android CLI 六个预设档位）
- 从 AVD 文件读取设备列表与详情
- 创建（有 `avdmanager` 时直接按目标 ID 与自定义目录创建，回退到 Android CLI 临时档位改写；均支持自定义硬件）、编辑、重命名/迁移、克隆计划的编译与执行（支持调用方自定义步骤与崩溃恢复），以及删除
- 运行实例、开机状态、启动（含冷启动、指定快照、禁止保存快照、清除数据、无窗口、多实例）与停止
- 命名快照的列表、保存、加载、删除，以及快速启动快照失效清理
- Swift 绑定

受配置、策略或布局限制的路径（例如关闭 `explicit_install` 或 `file_operations`、仅安装 `cmdline-tools` 但缺少 Java 17+、仅使用 Android CLI 时的独立 `ANDROID_AVD_HOME`、未支持的平台）返回 `capability_unavailable`，带结构化原因码与补救建议。调用方不会看到空结果或挂起的任务。

## 明确不做

- 构建、APK 安装、UI 自动化
- 通用的 adb 设备交互；adb 只用于生命周期需要的查询
- 已废弃的 `tools/bin`
- 自行实现 SDK 仓库协议；下载与安装仍调用官方工具

## 怎么读

按角色选入口，不必按文件编号读完。

| 角色 | 从这里开始 |
| --- | --- |
| 第一次使用 | [快速开始](getting-started.md) |
| 集成 Rust / Swift | [概念](guide/concepts.md)、[策略](guide/policy.md)、[SDK 包](guide/packages.md)、[设备](guide/devices.md)、[组合计划](guide/plans.md)、[运行时](guide/runtime.md)、[Swift](guide/swift.md) |
| 查错误码、能力、JSON | [错误](reference/errors.md)、[能力](reference/capabilities.md) |
| 理解设计 | [架构](explanation/architecture.md)、[环境与路由](explanation/environment.md) |
| 改库 | [进程执行](internals/process.md)、[工具驱动](internals/drivers.md)、[测试](internals/testing.md) |

[findings/](findings/README.md) 只记录对官方工具的实测事实，不写设计决定。
