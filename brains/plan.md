# 待办与规划

本文只记录尚未落地的待办项与待验证问题。每完成一项：

1. 将现状与设计原理写入 `docs/` 对应主题页；
2. 从本文删除已完成条目；
3. 用能力矩阵和测试表达边界，不让未实现入口静默返回空结果。

## 1. `cmdline-tools` 工具链接入

- [ ] 实现 `sdkmanager`、`avdmanager` 驱动与版本化 fixture。
- [ ] 环境探测检查本机 Java / `JAVA_HOME` 可用性，调用 `cmdline-tools` 时通过 `ToolEnvironment.java_home` 注入。
- [ ] 使用 `avdmanager list device -c` 提供完整机型目录与显示名（替代 Android CLI 仅有的 6 个预设档位）。
- [ ] 有 `avdmanager` 时直接按目标 ID 与自定义目录（`-p`）创建设备，解除占用临时档位名与忽略独立 `ANDROID_AVD_HOME` 的限制；保留 Android CLI 路径作为备选。

## 2. 未实现的领域能力

### SDK 包管理

- [ ] `packages_list_available`：查询远程可安装包，支持按 API、tag、ABI 过滤。
- [ ] `packages_install`、`packages_remove`（含清理卸载后残留的空父目录）、`packages_update`（在 `Kit`、CLI、FFI 补齐 `update` 入口）。
- [ ] 接入 SDK 许可哈希预检（`env::license_hash_accepted`）。
- [ ] `process::Runner` 支持流式输出读取，结合输出流或 `.part` 文件提供实时日志与按比例的安装进度（`Event::Progress`）。

### 设备硬件自定义与编辑类计划

- [ ] `devices_plan_create_custom_hardware`：放开 `HardwareConfig`（内存、CPU、分辨率），补齐屏幕密度、存储大小、GPU 模式、设备外框等硬件字段与 `config.ini` 改写。
- [ ] `devices_plan_edit`：修改显示名、硬件配置与默认启动方式。
- [ ] `devices_plan_move`：重命名 AVD ID 或迁移存储目录。
- [ ] `devices_plan_duplicate`：复制/克隆 AVD，并清理运行时锁文件与旧快照。
- [ ] 在 `PlanKind`、`PlanIntent`、`Kit`、CLI、FFI 中补齐上述计划类型与入口。
- [ ] 实现 `PlanStepKind::CallerCustom` 调用方自定义步骤。
- [ ] 写入持久计划日志，构造 `Kit` 时报告崩溃遗留的未完成计划并提供恢复或清理操作。

### 运行时扩展

- [ ] `runtime_start_custom`：放开 `StartOptions`（`cold`、`wipe_data`、`headless`、`multi_instance`），实现多实例空闲端口分配与冲突规避。
- [ ] `runtime_stop_all`：在 `Kit`、CLI、FFI 补齐停止全部运行实例的入口。
- [ ] 实现 `BootStatus::Stuck` 开机卡死判定。

### 快照管理

- [ ] 在 `model`、`Kit`、CLI、FFI 补齐 `snapshots_list`、`snapshots_save`、`snapshots_load`、`snapshots_delete` 的数据结构与入口。
- [ ] 快照通道优先评估 emulator gRPC，协议不兼容时回退到 adb；强制停止或修改镜像后使快速启动快照失效。

## 3. 配置、策略与补救建议

- [ ] 放开 `Policy` 非默认值并接入执行层：`implicit_install`、`explicit_install`、`license_acceptance`、`file_operations`、`android_cli_metrics`。
- [ ] 放开 `KitConfig` 中的 `tool_preference`（覆盖路由候选顺序）、`timeouts`（命令与生命周期超时）、`backup_dir`（文件事务备份目录）。
- [ ] 填充 `Reason.remedies`：为缺工具、Android CLI 未完成首次运行、缺系统镜像、许可未接受等场景生成结构化 `Remedy`（`Manual` 命令或 `LibraryOperation`）。

## 4. 平台、架构与代码清理

- [ ] 支持 macOS x86_64、Linux x86_64 / arm64（开放 `Host.supported`，补齐 Linux 环境探测、运行发现目录与 KVM 硬件加速检查）。
- [ ] 在支持 KVM 的 Linux runner 上增加集成测试。
- [ ] Swift 构建与打包脚本增加 macOS x86_64 切片支持。
- [ ] 清理代码中残留的 Windows 枚举分支与环境变量探测（`model::Platform::Windows`、`platform` 中的 `target_os = "windows"`、`env` 中的 `USERPROFILE` / `LOCALAPPDATA`），与 `AGENTS.md`“不支持 Windows”保持一致。

## 5. 出口、多语言绑定与分发

- [ ] CLI 补齐 `packages` 子命令组（先暴露已实现的 `list-installed`，再接入安装/卸载/更新）、`--sdk-root` 等全局配置参数，以及 `runtime start` 的启动选项参数。
- [ ] 实现 stdio JSON-RPC 2.0 服务模式、OpenRPC 描述与 JSON Schema 生成。
- [ ] 多语言绑定：Node（napi-rs）、Python（PyO3 + maturin）、Go（基于服务模式的纯 Go 客户端）；Kotlin 是否使用 UniFFI 后续决定。
- [ ] 确定正式名称并按 `AGENTS.md` 清单替换 `avdkit`；解除 `publish = false`，触发 Swift Release，配置 crates.io、CLI GitHub Releases、Homebrew tap 及 Node / Python / Go 生态发布。

## 6. 文档与仓库门面

- [ ] 编写 `README.zh.md`（当前为空）并补全 `README.md`（功能概览、快速示例与 `docs/` 导航）。
- [ ] 修复 `docs/README.md` 指向 `findings/README.md` 的断链。
- [ ] 补齐面向完整项目的 `docs/` 页面：新增包管理指南（`guide/packages.md`），将 `guide/plans.md` 扩展为通用组合计划说明，在 `reference/` 下补充完整的 JSON / NDJSON 数据契约参考（`EnvironmentReport`、`Device`、`Plan`、`Event`、`OperationResult`）。
- [ ] 修正文档与代码现状的偏差：`docs/reference/capabilities.md` 中实现名 `emulator` 改为 `emulator_binary`；`docs/internals/drivers.md` 中修正 Android CLI 版本解析与错误分类“只在驱动测试中使用”的过时描述。

## 7. 待验证问题

- [ ] `android sdk install` 在许可文件不存在时是否自动写入许可哈希。
- [ ] 启动失败判定窗口与停止确认超时的预设值。
- [ ] `adb emu avd discoverypath` 在当前 emulator 版本上的行为。
- [ ] 是否用 `adb_client` 替代部分 adb 子进程调用（体积、稳定性和 adb server 兼容性）。
- [ ] 下载总大小的来源，以及取消安装后 `.part` 文件的去向。
- [ ] 已启动过的 AVD 再改写镜像（已有 `userdata-qemu.img`）是否可用。
- [ ] Linux 上 Android CLI 的安装位置、运行发现文件和环境变量来源。
