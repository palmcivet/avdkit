# 运行时

运行时闭环组合 adb、平台发现文件和 emulator 进程。公开 API 不依赖 Android CLI 的对齐表格，也不把残留锁文件单独当作运行证据。

当前实现的运行时闭环覆盖 **macOS arm64** 与 **Linux arm64**。其他平台或架构可以完成环境探测，但领域能力包含 `platform_not_supported`。

```rust
use avdkit::{SnapshotId, StartOptions};

let instances = kit.running().await?;
let status = kit.boot_status(&id).await?;
let start = kit.start(id.clone(), StartOptions::default());
let stop = kit.stop(id.clone());
let stop_all = kit.stop_all();

let snapshots = kit.list_snapshots(&id).await?;
let snap = SnapshotId::new("ci_ready")?;
let save = kit.save_snapshot(id.clone(), snap.clone());
let load = kit.load_snapshot(id.clone(), snap.clone());
let delete = kit.delete_snapshot(id, snap);
```

## 运行实例发现

环境快照中的 `paths.runtime_root` 由平台层提供：macOS 使用 `~/Library/Caches/TemporaryItems/avd/running`，Linux 优先使用 `$XDG_RUNTIME_DIR/avd/running`（未设置或为空时回退 `~/.cache/avd/running`），其中 `pid_<pid>.ini` 记录 `avd.id`、`port.serial` 等值。

`running()` 先执行 `adb devices -l`，再按以下顺序确定每个 emulator serial 的 AVD ID：

1. 使用 serial 对应的发现文件，并确认文件名中的 PID 仍属于 emulator 进程
2. 对 adb 状态为 `device` 的实例读取 `ro.boot.qemu.avd_name`
3. 最后用两秒超时调用 `adb emu avd name`

失效发现文件被忽略。发现文件提供可靠 PID 时，`RunningInstance.pid` 为 `present`；通过 adb 回退得到名称时 PID 为 `unavailable`。离线实例只有在仍有有效发现文件时才能返回。

## 进程身份

emulator 崩溃后，发现文件可能残留，文件名中的 PID 之后可能被系统分配给无关进程。仅凭 PID 存活就发信号，会误杀用户的其他进程。因此每次采信发现文件、判断停止是否完成、发送 SIGTERM 或 SIGKILL 之前，都通过平台层读取该 PID 当前的可执行文件：只有文件名等于平台的 emulator 可执行文件名，或以 `qemu-system-` 开头时，才视为 emulator。macOS 使用 `proc_pidpath`，Linux 读取 `/proc/<pid>/exe`；其他平台返回 `platform_not_supported`，而不是假定进程不存在。

## 开机状态

`boot_status()` 没有找到实例时返回 `offline`；adb 尚未进入 `device` 状态或系统服务尚未就绪时返回 `booting`；超过连接或开机时间上限仍未就绪时返回 `stuck`。

`ready` 同时要求：

- `getprop sys.boot_completed` 输出 `1`
- `pm path android` 成功并返回 Android framework 包路径

`stuck` 通过存活发现文件的年龄无状态判定：模拟器进程存活但超过 60 秒仍未在 adb 进入 `device` 状态，或进入 `device` 状态后超过 300 秒仍未满足上述两项就绪条件时，报告 `stuck`。同一 AVD 存在多个实例时，任一实例处于 `stuck` 优先报告 `stuck`，否则任一实例尚未就绪时报告 `booting`。

开机期间的 offline、暂时 not found、命令失败或服务尚未发布都视为未就绪，而不是立即把启动操作判为工具错误。

## 脱离启动与启动选项

`runtime_start` 与 `runtime_start_custom` 同时要求宿主机硬件虚拟化加速就绪（macOS `Hypervisor.framework` 或 Linux 可读写的 `/dev/kvm`）、`emulator` 与 `adb` 可用；缺少硬件加速或当前用户无 `/dev/kvm` 读写权限时，能力状态与 `start()` 立即返回 `capability_unavailable`（原因码 `acceleration_unavailable` 并附带补救建议），不会盲目拉起模拟器。

默认启动直接执行 `emulator -avd <id>`（能力 `runtime_start`）；传入非默认 `StartOptions` 时检查 `runtime_start_custom` 并追加对应参数：

- `snapshot: Some(id)`：预检确认 `<avd>.avd/snapshots/<id>/snapshot.pb` 清单文件存在后传入 `-snapshot <id>`；快照不存在或未完整落盘时在启动前返回 `precondition_failed`
- `cold: true`：传入 `-no-snapshot-load`
- `no_snapshot_save: true`：传入 `-no-snapshot-save`
- `wipe_data: true`：传入 `-wipe-data`
- `headless: true`：传入 `-no-window`
- `multi_instance: true`：在 `5554..=5584` 偶数端口范围内跳过已发现实例与同进程并发预留端口，并通过本地回环绑定验证 `(port, port + 1)` 端口对空闲后传入 `-port <port> -read-only`

选项组合在启动前执行静态校验：

- `wipe_data` 与 `multi_instance` 互斥：`-read-only` 以只读共享底层数据镜像为前提，不能同时重置数据分区，组合传入返回 `invalid_input`
- `cold` 与 `snapshot` 互斥：不能同时禁用快照加载又指定要加载的命名快照，组合传入返回 `invalid_input`
- `wipe_data` 与 `snapshot` 互斥：不能同时重置用户数据分区又从已保存快照恢复状态，组合传入返回 `invalid_input`

平台层让 emulator 成为新会话首进程，因此启动它的调用进程、Rust future 或宿主应用退出后，模拟器不会因继承父进程组而被终止。

stdin 连接空设备，stdout 与 stderr 分别写入库数据目录 `<data_root>/logs/<id>/`（多实例下为 `<data_root>/logs/<id>/port-<port>/`）下的日志文件，不创建无人读取的管道。启动操作依次等待：

1. 存活的发现文件，预设超时 15 秒
2. adb 中对应的 serial，预设超时 60 秒
3. 两项开机条件，预设总超时 300 秒（可通过 `KitConfig.timeouts.boot_seconds` 覆盖；若小于 15 秒或 60 秒，前两阶段窗口自动同步收敛）

使用默认选项且目标已经运行时，不启动第二个进程，而是按同样的开机条件等待现有实例就绪，预设超时同为 300 秒（或 `boot_seconds`）；等待期间实例消失则返回 `launch_failed`。因此 `DeviceStarted` 始终表示 Android 已就绪，与实例是否由本次调用启动无关。若传入了非默认的 `cold`、`no_snapshot_save`、`snapshot`、`wipe_data` 或 `headless`（且未启用 `multi_instance`）而目标已在运行，则返回 `device_running`，避免静默忽略调用方请求的启动方式。启用 `multi_instance` 时始终启动新实例，并按本次分配的端口与进程 PID 追踪该实例。

本次启动的 emulator 在等待期间提前退出或阶段超时时，执行器会结合当前所处启动阶段与捕获的 `stdout` / `stderr` 尾部特征进行归因，将日志和退出状态放入 `Diagnostic`：

- 命中锁冲突特征（如 `Running multiple emulators with the same AVD`）时，会复核是否存在其他存活的同 AVD 进程：若确实存在运行实例则返回 `device_running`（建议 `runtime_stop` 或启用 `multi_instance`），若无存活进程则归因为 `launch_failed`（原因码 `stale_lock`，附带清理残留 `*.lock` 文件的命令建议）
- 命中宿主机虚拟化故障（如 `/dev/kvm: Permission denied` 或 HVF 初始化失败）时，归因为 `launch_failed`（原因码 `acceleration_unavailable` 并附带宿主机对应的修复命令）
- 命中 GPU / EGL / Vulkan / gfxstream 初始化失败（含进程未退出而卡死在发现或开机阶段的情形）时，归因为 `launch_failed`（原因码 `gpu_initialization_failed`，建议通过 `devices_plan_edit` 切换为软件渲染 `swiftshader_indirect`）
- 命中非法命令行参数、磁盘空间不足或系统镜像路径损坏时，分别附加 `invalid_arguments`、`insufficient_disk_space` 或指向 `packages_install` 的 `capability_unavailable` 原因与补救建议
- 归因遵循阶段因果约束：例如一旦模拟器已在 `adb` 连接并进入系统服务等待阶段，命令行参数、文件锁、系统镜像与硬件虚拟化加速在物理上均已就绪，不会因正常启动日志中的子系统名称被误判为早期故障

超时或取消会强制清理本次启动的进程组；已在运行的实例不属于本次操作，不会被清理。

## 模拟器日志查询

`emulator_logs(&id, tail_lines)`（能力 `runtime_logs`，实现名 `avd_files`）读取库数据目录 `<data_root>/logs/<id>/` 下该 AVD 最近一次运行（含默认实例或 `port-<port>/` 多实例子目录）捕获的 `stdout.log` 与 `stderr.log`：

- 返回 `EmulatorLogs`，包含 `stdout_path`、`stderr_path`（`Field<PathBuf>`）以及按行截断的尾部内容 `stdout_tail`、`stderr_tail`（`Field<String>`）
- `tail_lines` 为 `None` 时默认读取最后 200 行；传入 `Some(0)` 返回 `invalid_input`
- 目标 AVD 索引存在但尚未启动过时，路径与尾部字段均为 `unavailable`；索引与日志均不存在时返回 `device_not_found`
- 调用 `delete_device(id)` 删除设备时会一并清理该 AVD 对应的日志目录

## 停止与强制终止

默认优先路由到 `adb_emu_kill`（可通过 `KitConfig.tool_preference` 改为优先使用 `android_cli`）。有 adb 且选中 `adb_emu_kill` 时，`stop(id)` 对该 AVD 下所有已发现运行实例执行 `adb -s <serial> emu kill`，随后同时等待 serial 从 adb 消失以及发现文件中的 emulator 进程退出。两项都满足才报告成功。PID 已被无关进程复用时视为 emulator 已退出，也不会收到信号；若实例没有已知宿主 PID（仅通过 adb 回退识别），优雅等待超时后直接返回 `timeout`，不会进行无效的信号升级等待。

优雅停止十秒（可通过 `KitConfig.timeouts.stop_seconds` 覆盖）后仍未完成时：

1. 发送 `Warning`，说明强制停止可能损坏快照
2. 向模拟器进程组发送 SIGTERM，再等待五秒
3. 仍未退出则发送 SIGKILL，再等待五秒
4. 进程退出后，仅对实际收到强制信号的 AVD 清理 `default_boot` 快速启动快照（删除 `snapshots/default_boot`、`read-snapshot.txt` 与 `snapshot.trace`），防止下次启动恢复损坏的状态

adb 不可用但 Android CLI 可用时，固定路由回退到 `android emulator stop <id>`，仍用存活发现文件中的 PID 确认退出并在需要时升级信号。已经停止的目标按幂等成功处理。

`stop_all()`（能力 `runtime_stop_all`）使用同一停止与信号升级策略停止当前发现的全部运行实例，完成后返回 `OperationResult::DevicesStopped { ids }`；其中优雅退出的实例保留各自的 `default_boot` 快照，只有被信号强制终止的实例才会失效其快速启动快照。无运行实例时幂等返回空列表。

## 快照管理

`SnapshotId` 在构造和反序列化时执行校验：不能为空，不能以 `.` 或 `-` 开头，不能包含 `/`、`\`、空白字符、控制字符、引号（`'`、`"`）或 `;`。

### 列表

`list_snapshots(&id)`（能力 `snapshots_list`，实现名 `avd_files`）直接扫描 `<avd>.avd/snapshots/` 下的子目录，不要求模拟器正在运行，也不依赖外部工具：

- 目标 AVD 索引不存在时返回 `device_not_found`
- `snapshots/` 目录不存在时返回空列表
- 仅将包含 `snapshot.pb` 清单文件的子目录视为有效快照，忽略非目录项、非法快照名、未完整落盘的残缺目录以及扫描期间被并发删除的条目
- 递归累加每个快照目录内普通文件的字节数，填入 `Snapshot.size_bytes`（`Field<u64>`），并按快照 ID 排序返回

### 保存与加载

`save_snapshot(id, snapshot)`（能力 `snapshots_save`）和 `load_snapshot(id, snapshot)`（能力 `snapshots_load`）通过 `adb_emu_snapshot` 实现，返回 `Operation`：

1. 获取目标 AVD 的进程内写锁与目录锁，并确认设备索引存在
2. 探测目标 AVD 的运行实例：未运行、在 adb 中尚未进入 `device` 状态，或存在多个并行实例时返回 `precondition_failed`
3. `save_snapshot` 额外要求该实例已满足开机就绪条件（`sys.boot_completed == 1` 且 `pm path android` 成功），避免保存半开机状态；`load_snapshot` 只要求实例已在 adb 连接，允许在开机过程中直接恢复到目标快照
4. 执行 `adb -s <serial> emu avd snapshot save|load <snapshot>`（预设超时 5 分钟，可通过 `KitConfig.timeouts.snapshot_seconds` 覆盖），将输出转发为 `Event::Log`，完成后返回 `OperationResult::SnapshotSaved` 或 `SnapshotLoaded`；若保存中途失败，顺手清理可能已创建的同名空目录

### 删除

`delete_snapshot(id, snapshot)`（能力 `snapshots_delete`）默认优先路由到 `adb_emu_snapshot`，`adb` 不可用或 `tool_preference` 指定 `avd_files` 时走 `avd_files`：

- **单实例在线（`adb_emu_snapshot`）**：通过 `adb -s <serial> emu avd snapshot del <snapshot>` 删除，并在命令成功后清理可能残留的同名空目录，不触碰运行中实例正在使用的 `read-snapshot.txt`；若目标存在多个运行实例或实例尚未在 adb 连接，返回 `precondition_failed`。
- **设备离线**：检查 `policy.file_operations`，在进程写锁与目录锁保护下直接删除 `<avd>.avd/snapshots/<snapshot>` 目录（不要求 `snapshot.pb` 存在，以便清理中断或损坏残留的半成品快照目录；目录本身不存在时返回 `precondition_failed`）；删除 `default_boot` 时一并清理 `read-snapshot.txt` 与 `snapshot.trace`。若无 `adb` 但存活发现文件表明该 AVD 仍在运行，返回 `device_running`。

### 快速启动快照失效

以下场景会自动清理 `<avd>.avd/snapshots/default_boot`、`read-snapshot.txt` 与 `snapshot.trace`，确保下次默认启动自动退回冷启动，而不是恢复不兼容或已损坏的映像：

- 停止操作超时并升级到 `SIGTERM` / `SIGKILL` 强制终止进程后
- 创建计划改写系统镜像（`CreateTransaction::set_image`）后
- 编辑计划修改硬件配置并提交事务（`EditTransaction::commit`）后；若编辑计划在后续步骤失败并触发回滚补偿，原有的 `default_boot` 快照保持不变

## 取消与平台边界

启动、开机探测、停止命令和轮询使用同一个 `CancellationToken`。查询命令有短超时，可能挂起的 `emu avd name` 不会阻塞整个发现流程。

新会话建立、进程身份查询和进程组信号只在 `platform` crate 中实现。未实现的平台上，这些原语返回“不支持”错误并映射为 `platform_not_supported`，不会静默报告成功。进程执行细节见[进程执行](../development/internals/process.md)。
