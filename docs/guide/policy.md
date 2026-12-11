# 策略与配置

本文说明 `KitConfig` 的检查、各项策略、工具偏好、超时和备份。能力和预检见 [核心概念](concepts.md)。

## 提交配置

创建 `Kit` 时一次提交整份配置。探测开始之前就会检查。非法参数让 `Kit::new` 和 `Kit::new_async` 立刻返回 `invalid_input`。不会只生效其中几项。

```rust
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

检查规则：

- `tool_preference.entries` 只能填 `KNOWN_IMPLEMENTATIONS` 里的实现名。
- `timeouts` 里每个非空秒数必须大于 0。
- `backup_dir` 必须是绝对路径，不能是根目录，也不能包含 `.` 或 `..`。

## 策略

默认策略不隐式下载，也不自动接受许可。它允许你显式管理包，也允许改写 AVD 文件。

### 隐式安装

`implicit_install` 默认为 `false`。

为 `false` 时，创建计划发现系统镜像未安装，直接返回 `package_not_found`。`Error.reasons` 里带一条指向 `packages_install` 的 `LibraryOperation` 补救。

为 `true` 时，预检先确认有 `android_cli` 或 `sdkmanager`，并按 `license_acceptance` 看许可。`create` 步骤里先下载并解压缺失的系统镜像，再创建设备。进度通过 `Event::Log` 和 `Event::Progress` 送出。结束时刷新缓存里的已安装包。后面的步骤若失败并回滚，库清掉这次创建的 AVD。已经装进 SDK 的系统镜像保留，并发出 `Event::Warning`。

它和 `explicit_install` 互不代替。关掉「创建时顺便安装」，你仍可以调用 `install`。关掉 `explicit_install`、打开 `implicit_install` 时，创建计划仍可补镜像。

### 显式包管理

`explicit_install` 默认为 `true`。它控制能不能直接调用 `install`、`remove` 和 `update`。

设为 `false` 时，`packages_install`、`packages_remove` 和 `packages_update` 变为 `unavailable`。原因码是 `capability_unavailable`。补救是一条 `Manual`，说明要打开 `policy.explicit_install`。`list_installed` 和 `list_available` 不受影响。

### 许可

`license_acceptance` 默认为 `never`，也可以是 `allow`。已接受的判断只看 `<sdk>/licenses/android-sdk-license` 是否包含标准 SHA-1：`24333f8a63b6825ea9c5514f83c2829b004d1fee`。

`never`：`install`、`update`，以及会隐式安装的创建，在启动工具前检查许可文件。文件缺失、不可读或哈希不符时，返回 `precondition_failed`。补救说明怎么写入哈希，或怎么改成 `allow`。库不会启动下载。

`allow`：标准哈希还不在文件里时，库先把它写入 `<sdk>/licenses/android-sdk-license`，再启动工具。写入用同目录临时文件，`sync_all` 之后原子改名。

### 文件操作

`file_operations` 默认为 `true`。它控制库能不能改写 AVD 索引、配置和快照目录。

设为 `false` 时：

- `devices_plan_create`、`devices_plan_create_custom_hardware`、`devices_plan_edit`、`devices_plan_move`、`devices_plan_duplicate` 变为 `unavailable`。
- `recover_incomplete_plans` 同样不可用。原因码是 `capability_unavailable`。
- `snapshots_delete` 不再使用离线的文件实现。`adb` 可用时，仍可对已启动的实例在线删除。对未启动的设备调用 `delete_snapshot` 会返回 `precondition_failed`。
- `devices_list`、`devices_get`、`snapshots_list` 这些只读查询不受影响。

### 指标

`android_cli_metrics` 默认为 `inherit`。这时不附加 `--no-metrics`。设为 `no_metrics` 时，环境探测和之后的 `android` 命令都会带上 `--no-metrics`。

## 工具偏好

`tool_preference` 只影响同一能力有多个实现时的顺序。例如机型、创建和删除在 `avdmanager` 与 `android_cli` 之间选择。包操作在 `android_cli` 与 `sdkmanager` 之间选择。停止在 `adb_emu_kill` 与 `android_cli` 之间选择。快照删除在 `adb_emu_snapshot` 与 `avd_files` 之间选择。

它不放宽 `Policy`。表里第一次出现的名字排在前面。没写到的候选保持原来的相对顺序，当作回退。

## 超时和备份

### 超时

`Timeouts` 的单位是秒。空着就用下表的预设。

| 字段 | 不填时 | 管什么 |
| --- | --- | --- |
| `command_seconds` | 普通命令 30 秒，adb 查询 5 秒 | 环境探测、短命令，以及运行时和快照里的 adb 查询。填了以后，这两类都用这个秒数。 |
| `boot_seconds` | 300 秒 | 等待开机，以及 `boot_status` 判定 `stuck` 的窗口。小于 15 秒或 60 秒时，发现和 adb 连接的等待也会缩短到这个值。 |
| `stop_seconds` | 10 秒 | 先等待进程自己退出。超时后再发 `SIGTERM` 和 `SIGKILL`。 |
| `snapshot_seconds` | 300 秒 | `adb emu avd snapshot` 的保存、加载和在线删除。 |
| `package_seconds` | 1800 秒 | `android sdk` 或 `sdkmanager` 的安装、更新和删除。 |

### 备份目录

`backup_dir` 是创建、编辑、迁移在改文件之前存放原文件的根目录。默认是 `<data_root>/backups`。每个操作使用 `<backup_dir>/<operation_id>`。未完成计划日志会记下这次实际用的 `backup_root`。所以后来用另一份配置调用 `recover_incomplete_plans()`，仍能找到并清掉崩溃前的备份。

## 不能关掉的行为

下面这些不是策略开关：

- 管理这份 SDK 的 `android` 命令带 `--sdk=<选中的根目录>`。`sdkmanager` 带 `--sdk_root=<选中的根目录>`。这样 `~/.androidrc` 或脚本位置不会把命令带到另一份 SDK。
- 许可只看许可文件里的哈希，不看会随版本变化的交互提示。
- 不改用户全局文件来绕过认证，例如 `~/.emulator_console_auth_token`。
- 不把官方工具的退出码直接当成成功。退出码为 0 仍可能失败。
- 取消和超时会停掉这次调用创建的整个进程组。
