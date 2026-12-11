# 策略与配置

当 `Kit` 收到操作请求时，能力、策略和预检共同决定“可以做”以及“是否应该做”。三者不能混为一谈，概念摘要见[核心概念](concepts.md)。

本文说明 `KitConfig` 的校验规则、各项策略语义、路由偏好、超时与事务备份配置，以及不能关闭的安全契约。

## `KitConfig` 与构造期校验

调用方在创建 `Kit` 时一次性提交配置：

```rust
use avdkit::{AndroidCliMetrics, Kit, KitConfig, LicenseAcceptance};

let mut config = KitConfig::default();
config.sdk_root = Some("/opt/android-sdk".into());
config.policy.implicit_install = true;
config.policy.license_acceptance = LicenseAcceptance::Allow;
config.policy.android_cli_metrics = AndroidCliMetrics::NoMetrics;
config.tool_preference.entries = vec!["android_cli".into()];
config.timeouts.command_seconds = Some(45);
config.backup_dir = Some("/var/tmp/avdkit-backups".into());

let kit = Kit::new_async(config).await?;
```

配置在环境探测之前整体校验。非法参数会使 `Kit::new` / `Kit::new_async` 立即返回 `invalid_input`，不会出现部分字段生效、部分字段被忽略的状态：

- `tool_preference.entries` 只接受 `ImplementationId`（`KNOWN_IMPLEMENTATIONS`）中声明的稳定实现标识
- `timeouts` 中的任意非空超时秒数必须大于 `0`
- `backup_dir` 必须是規範化的非根绝对路径，不能包含 `.` 或 `..`

## 副作用策略（`Policy`）

默认策略针对库和自动化调用设计：不做隐藏下载，不自动接受协议，但允许调用方明确请求包管理和 AVD 文件操作。

### 隐式依赖安装（`implicit_install`）

`implicit_install` 默认为 `false`。

- 为 `false` 时：创建计划预检发现目标系统镜像未安装，直接返回 `package_not_found`，并在 `Error.reasons` 中附带指向 `packages_install` 的 `LibraryOperation` 补救建议。
- 为 `true` 时：创建计划预检先确认有可用的包管理工具（`android_cli` 或 `sdkmanager`）并按 `license_acceptance` 检查 SDK 许可状态；进入 `create` 步骤后，先复用包安装链路下载并解压缺失的系统镜像（实时转发 `Event::Log` 与 `Event::Progress`），确认镜像在磁盘就绪后再调用 `avdmanager` 或 Android CLI 创建设备，并在操作结束时自动刷新缓存的 SDK 包快照。若后续步骤失败触发回滚，新创建的 AVD 会被清除，已安装入 SDK 的系统镜像保留并发出 `Event::Warning`。

它与 `explicit_install` 相互独立：禁止“创建时顺便安装”不等于禁止调用方显式调用 `install`；反之，关闭 `explicit_install` 但开启 `implicit_install` 时，创建计划仍可按策略补齐镜像。

### 显式包管理（`explicit_install`）

`explicit_install` 默认为 `true`，控制调用方能否直接发起 `install`、`remove` 或 `update`。

设为 `false` 时，`packages_install`、`packages_remove` 和 `packages_update` 在能力矩阵中变为 `unavailable`（原因码 `capability_unavailable`，附带启用 `policy.explicit_install` 的 `Manual` 补救建议），只读的 `list_installed` 与 `list_available` 不受影响。

### 许可协议接受（`license_acceptance`）

`license_acceptance` 默认为 `never`，可选 `allow`。已接受状态通过 `<sdk>/licenses/android-sdk-license` 中是否包含标准 SHA-1 哈希（`24333f8a63b6825ea9c5514f83c2829b004d1fee`）判断：

- `never`：`install`、`update` 以及触发隐式安装的 `create_device` 在启动工具前预检许可文件；缺失、不可读或哈希不匹配时直接返回 `precondition_failed`，并在 `Error.reasons` 中给出写入许可哈希或开启 `allow` 的补救命令，不启动底层下载进程。
- `allow`：在持有 SDK 包目录锁后，若标准哈希尚未存在，库以同目录临时文件写入、`sync_all` 后原子重命名的方式将标准哈希写入 `<sdk>/licenses/android-sdk-license`，再启动工具。

### AVD 文件操作（`file_operations`）

`file_operations` 默认为 `true`，控制库是否可以直接改写 AVD 索引、配置与快照目录。

设为 `false` 时：

- 依赖文件改写的计划能力（`devices_plan_create`、`devices_plan_create_custom_hardware`、`devices_plan_edit`、`devices_plan_move`、`devices_plan_duplicate`）以及 `recover_incomplete_plans` 变为 `unavailable`（原因码 `capability_unavailable`）。
- `snapshots_delete` 的 `avd_files` 离线备选路由不再可用；若 `adb` 可用，能力仍可通过 `adb_emu_snapshot` 对在线实例执行删除，但对离线设备调用 `delete_snapshot` 会返回 `precondition_failed`。
- 只读文件查询（`devices_list`、`devices_get`、`snapshots_list`）不受影响。

### Android CLI 指标策略（`android_cli_metrics`）

`android_cli_metrics` 默认为 `inherit`（调用时不附加 `--no-metrics`）。设为 `no_metrics` 时，环境探测（`--version`、`info sdk`）与所有领域 Android CLI 调用都会自动注入 `--no-metrics`。

## 工具偏好（`tool_preference`）

`KitConfig.tool_preference` 描述当同一能力存在多个候选实现时优先选用哪一个（例如 `devices_profiles`、`devices_plan_create`、`devices_delete` 在 `avdmanager` 与 `android_cli` 之间选择，`packages_*` 在 `android_cli` 与 `sdkmanager` 之间选择，`runtime_stop` 在 `adb_emu_kill` 与 `android_cli` 之间选择，`snapshots_delete` 在 `adb_emu_snapshot` 与 `avd_files` 之间选择）。它不会放宽 `Policy` 权限，因此单独放在 `Policy` 之外。

路由器按 `tool_preference.entries` 中首次出现的顺序将匹配的候选排到前面，未提及的候选保持原有相对顺序作为回退。

## 超时（`timeouts`）与事务备份目录（`backup_dir`）

`Timeouts` 支持按类别覆盖预设超时（单位均为秒，缺省使用内置预设值）：

| 字段 | 默认值 | 作用范围 |
| --- | --- | --- |
| `command_seconds` | CLI 30s / `adb` 查询 5s | 环境探测、预设机型、`sdk list`、计划中的短工具命令以及运行时与快照中的 `adb` 探针 |
| `boot_seconds` | 300s | 启动等待就绪与 `boot_status` 判定 `stuck` 的总开机窗口（若小于发现或 `adb` 连接预设窗口，自动同步收敛） |
| `stop_seconds` | 10s | 优雅停止等待退出的时限（超时后升级到 `SIGTERM` / `SIGKILL`） |
| `snapshot_seconds` | 300s | `adb emu avd snapshot save\|load\|del` 命令超时 |
| `package_seconds` | 1800s | `android sdk` 或 `sdkmanager` 安装、更新、卸载流式操作超时 |

`backup_dir` 覆盖创建、编辑、迁移计划在修改文件前存放原始文件备份的根目录（默认为 `<data_root>/backups`），每个操作使用独立的 `<backup_dir>/<operation_id>` 子目录。持久计划日志（`IncompletePlan`）会一并记录该操作实际使用的 `backup_root`，因此即使后续进程使用不同配置调用 `recover_incomplete_plans()`，也能准确还原并清理崩溃前的备份目录。

## 不能关闭的安全规则

以下行为是 avdkit 的执行契约，不属于可配置策略：

- Android CLI 与 `sdkmanager` 领域调用始终显式传入 `--sdk=<path>` / `--sdk_root=<path>`，避免 `~/.androidrc` 或脚本位置改变目标 SDK
- 许可状态只根据 SDK 许可哈希文件判断，不解析随版本变化的交互提示
- 不删除或改写用户全局文件（如 `~/.emulator_console_auth_token`）来绕过认证
- 不把底层工具的退出码直接暴露为公共成功语义
- 取消和超时始终清理本次调用拥有的整个进程组
