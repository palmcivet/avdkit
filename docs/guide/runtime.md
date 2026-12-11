# 运行时

本文说明怎么查看已启动的模拟器、启动、停止，以及管理快照。公开结果不依赖 Android CLI 的对齐表格，也不把残留锁文件单独当成设备已启动的证据。

支持 macOS arm64 和 Linux arm64。其他平台或架构可以完成环境探测，但这些能力带 `platform_not_supported`。

```rust
let instances = kit.running().await?;
let status = kit.boot_status(&id).await?;
let start = kit.start(id.clone(), StartOptions::default());
let stop = kit.stop(id.clone());
```

## 已启动的实例

发现文件目录在 `paths.runtime_root`。macOS 是 `~/Library/Caches/TemporaryItems/avd/running`。Linux 优先用 `$XDG_RUNTIME_DIR/avd/running`。该变量为空时，用 `~/.cache/avd/running`。其中 `pid_<pid>.ini` 记录 `avd.id`、`port.serial` 等。

`running()` 先执行 `adb devices -l`，再为每个 emulator serial 确定 AVD ID：

1. 用 serial 对应的发现文件，并确认文件名里的 PID 仍是 emulator。
2. 对 adb 状态为 `device` 的实例读取 `ro.boot.qemu.avd_name`。
3. 最后用两秒上限调用 `adb emu avd name`。

库忽略失效的发现文件。发现文件给出可靠 PID 时，`RunningInstance.pid` 为 `present`。只从 adb 得到名称时，PID 为 `unavailable`。未连上 adb 的实例，只有仍有有效发现文件时才会返回。

发现文件可能在模拟器退出后留下。文件名里的 PID 后来可能属于别的程序。所以采信发现文件、判断是否已退出、发送 `SIGTERM` 或 `SIGKILL` 之前，库都读取该 PID 当前的可执行文件。只有文件名等于本机的 `emulator`，或以 `qemu-system-` 开头，才当成 emulator。其他平台上，这个查询返回 `platform_not_supported`，而不是假定进程不存在。

## 开机状态

`boot_status()` 没有找到实例时返回 `offline`。adb 还不是 `device`，或系统服务还没就绪时，返回 `booting`。超过连接或开机时限仍未就绪时，返回 `stuck`。

`ready` 同时要求：

- `getprop sys.boot_completed` 的输出是 `1`。
- `pm path android` 成功，并返回 framework 包路径。

`stuck` 看发现文件的年龄，不在库里保存额外状态。默认下，进程还在、但超过 60 秒仍未在 adb 里变成 `device`，就是 `stuck`。已经是 `device`、但超过 300 秒仍不满足上面两项，也是 `stuck`。同一 AVD 有多个实例时，有一个 `stuck` 就报告 `stuck`。否则有一个还没就绪就报告 `booting`。

启动过程中的 offline、暂时找不到、命令失败或服务还没发布，都当成未就绪。不会立刻把启动判成工具错误。

`boot_seconds` 可以改 300 秒这个窗口。若把它设得比 60 秒更小，上面的 60 秒也会缩短到同一个值。见 [策略与配置](policy.md)。

## 启动

`runtime_start` 和 `runtime_start_custom` 要求硬件加速、`emulator` 和 `adb` 都可用。macOS 看 Hypervisor.framework。Linux 看当前用户能否读写 `/dev/kvm`。不满足时，能力和 `start()` 都返回 `capability_unavailable`，原因码是 `acceleration_unavailable`。库不会因此去启动模拟器。

默认选项执行 `emulator -avd <id>`，能力是 `runtime_start`。非默认的 `StartOptions` 检查 `runtime_start_custom`，并追加参数：

- `snapshot: Some(id)`：先确认 `snapshots/<id>/snapshot.pb` 存在，再传 `-snapshot <id>`。快照不存在或没写完时，启动前返回 `precondition_failed`。
- `cold: true`：`-no-snapshot-load`。
- `no_snapshot_save: true`：`-no-snapshot-save`。
- `wipe_data: true`：`-wipe-data`。
- `headless: true`：`-no-window`。
- `multi_instance: true`：在 `5554..=5584` 的偶数端口里找空闲的 `(port, port + 1)`，再传 `-port <port> -read-only`。

下面的组合在启动前返回 `invalid_input`：

- `wipe_data` 和 `multi_instance`。只读共享不能同时清空数据分区。
- `cold` 和 `snapshot`。不能既不加载快照、又指定要加载的快照。
- `wipe_data` 和 `snapshot`。不能既清空用户数据、又从快照恢复。

模拟器放在新会话里启动。启动它的进程、future 或宿主应用退出后，模拟器继续留着。标准输出和标准错误写到 `<data_root>/logs/<id>/`。多实例时写到 `<data_root>/logs/<id>/port-<port>/`。

然后依次等待：

1. 有效的发现文件。默认 15 秒。
2. adb 里出现对应 serial。默认 60 秒。
3. 上面两项开机条件。默认一共 300 秒，可用 `boot_seconds` 覆盖。若 `boot_seconds` 小于 15 或 60，前两段也会缩短到这个值。

默认选项下，目标已经启动时，不再启动第二个进程，而是等待现有实例就绪。等待期间实例消失，返回 `launch_failed`。因此 `DeviceStarted` 表示 Android 已就绪，不表示一定是这次调用启动的。

若指定了非默认的 `cold`、`no_snapshot_save`、`snapshot`、`wipe_data` 或 `headless`，且没有开 `multi_instance`，而目标已经启动，则返回 `device_running`。这样不会悄悄忽略你要的启动方式。`multi_instance` 总是再启动一个实例，并按这次的端口和 PID 跟踪它。

这次启动的进程若提前退出或某段超时，错误是 `launch_failed`，细节在 `Diagnostic` 和 `reasons` 里：

- 锁冲突，且确实还有另一个同名实例：`device_running`。可以先 `stop`，或改用 `multi_instance`。
- 锁冲突，但没有活着的实例：原因码 `stale_lock`。补救是清掉残留的 `*.lock`。
- 虚拟化失败，例如 `/dev/kvm` 没有权限，或 HVF 初始化失败：`acceleration_unavailable`。
- GPU、EGL、Vulkan 或 gfxstream 初始化失败：`gpu_initialization_failed`。可以用 `devices_plan_edit` 改成 `swiftshader_indirect`。
- 非法参数、磁盘空间不足、系统镜像路径损坏：分别是 `invalid_arguments`、`insufficient_disk_space`，或指向 `packages_install` 的 `capability_unavailable`。

已经连上 adb、进入等待系统服务之后，库不会再把日志里的子系统名字当成上面的早期失败。

超时或取消会停掉这次启动的进程组。库不停掉这次操作开始之前就存在的实例。

## 停止

默认实现是 `adb_emu_kill`。`tool_preference` 可以改成优先 `android_cli`。

选中 `adb_emu_kill` 时，`stop(id)` 对该 AVD 下每个已发现实例执行 `adb emu kill`。然后等待 serial 从 adb 消失，并且发现文件里的 emulator 进程退出。两项都满足才算成功。别的程序已经占用这个 PID 时，库视为 emulator 已退出，也不会向它发信号。实例没有已知 PID 时，优雅等待超时后直接返回 `timeout`，不再发信号。

默认再等 10 秒，可用 `stop_seconds` 覆盖。仍未退出时：

1. 发出 `Warning`。强制停止可能损坏快照。
2. 向进程组发送 `SIGTERM`，再等 5 秒。
3. 仍未退出则发送 `SIGKILL`，再等 5 秒。
4. 只有实际收到强制信号的 AVD，才会清掉 `default_boot` 快速启动快照，避免下次启动恢复损坏的状态。

没有 adb、但有 `android` 时，改用 `android emulator stop <id>`。仍然用发现文件里的 PID 确认退出，并在需要时升级信号。目标已经停止时，再调用一次也算成功。

`stop_all()` 用同一套规则停止当前发现的全部实例。结果是 `DevicesStopped { ids }`。自己退出的实例保留 `default_boot`。收到强制信号的实例会让快速启动快照失效。没有已启动实例时，返回空列表。

## 日志

`emulator_logs(&id, tail_lines)` 的能力是 `runtime_logs`，实现是 `avd_files`。它读取 `<data_root>/logs/<id>/` 下最近一次的 `stdout.log` 和 `stderr.log`。多实例时包含 `port-<port>/`。

- 返回路径和按行截断的尾部。路径和尾部都是 `Field`。
- `tail_lines` 为 `None` 时读最后 200 行。`Some(0)` 返回 `invalid_input`。
- 索引在、但还没启动过时，路径和尾部都是 `unavailable`。索引和日志都不在时，返回 `device_not_found`。
- `delete_device(id)` 会一并删除该设备的日志目录。

## 快照

`SnapshotId` 不能为空，不能以 `.` 或 `-` 开头，也不能包含 `/`、`\`、空白、控制字符、引号或分号。

### 列表

`list_snapshots(&id)` 的能力是 `snapshots_list`，实现是 `avd_files`。它扫描 `<avd>.avd/snapshots/`，不要求模拟器已启动。

- 没有该设备的索引时，返回 `device_not_found`。
- 没有 `snapshots/` 目录时，返回空列表。
- 只有含 `snapshot.pb` 的子目录算有效快照。非法名字、没写完的目录，以及扫描期间消失的条目，都会跳过。
- `size_bytes` 是该目录里普通文件的字节总和。结果按快照 ID 排序。

### 保存和加载

`save_snapshot` 和 `load_snapshot` 的实现是 `adb_emu_snapshot`，返回 `Operation`。

1. 确认设备索引存在，并取得该设备的写锁。
2. 未启动、adb 还不是 `device`，或有多个并行实例时，返回 `precondition_failed`。
3. 保存还要求实例已开机就绪，避免记下半开机的状态。加载只要求 adb 已连接，开机过程中也可以恢复到目标快照。
4. 执行 `adb emu avd snapshot save` 或 `load`。默认 5 分钟，可用 `snapshot_seconds` 覆盖。输出变成 `Event::Log`。结果是 `SnapshotSaved` 或 `SnapshotLoaded`。保存中途失败时，清掉可能已经创建的同名空目录。

### 删除

`delete_snapshot` 默认走 `adb_emu_snapshot`。没有 adb，或 `tool_preference` 指定 `avd_files` 时，走文件删除。

在线且只有一个实例时，执行 `adb emu avd snapshot del`。成功后清掉可能留下的同名空目录。不改正在使用的 `read-snapshot.txt`。多个实例，或实例还没连上 adb 时，返回 `precondition_failed`。

设备未启动时，要求 `file_operations`。库直接删除 `snapshots/<snapshot>` 目录。不要求 `snapshot.pb` 存在，以便清掉写到一半的目录。目录本身不存在时返回 `precondition_failed`。删除 `default_boot` 时，一并清掉 `read-snapshot.txt` 和 `snapshot.trace`。没有 adb、但发现文件表明该设备仍在时，返回 `device_running`。

下面几种情况会清掉 `default_boot`、`read-snapshot.txt` 和 `snapshot.trace`，让下次默认启动改为冷启动：

- 停止超时并升级到 `SIGTERM` 或 `SIGKILL` 之后。
- 创建计划改写了系统镜像之后。
- 编辑计划改了硬件并提交之后。编辑若在后面的步骤失败并回滚，原来的 `default_boot` 保持不动。
