# 设备与机型

机型目录默认调用 `avdmanager`。没有可用的 `avdmanager` 时，改用 Android CLI 的六个预设档位。设备列表和详情直接读 AVD 文件。两条路都先查能力，并返回同一套 `model` 类型。

创建、编辑、迁移、克隆和删除见 [组合计划](plans.md)。已启动的实例见 [运行时](runtime.md)。

## 机型目录

`devices_profiles` 要求主机是 macOS arm64 或 Linux arm64。顺序可以用 `tool_preference` 调整。

- 有就绪的 `avdmanager`（装了 `cmdline-tools`，并且 Java 17 或更高可用）时，实现名是 `avdmanager`。
- 否则，若 `android` 就绪，实现名是 `android_cli`。
- 两个都不可用时，能力为 `unavailable`。原因是各候选的 `tool_not_found` 或 `tool_not_ready`，不含 `not_implemented`。

```rust
let profiles = kit.profiles().await?;
for profile in profiles {
    println!("{}: {:?}", profile.id, profile.display_name);
}
```

两条路径用 `Field` 区分，不补造数据。

`avdmanager` 调用 `avdmanager list device`。它给出机型 ID（可以含空格，例如 `Galaxy Nexus`）、`Name` 显示名、`OEM`，以及可选的 `Tag`。`form_factor` 归纳为 `phone`、`tablet`、`foldable`、`tv`、`wear`、`automotive`、`desktop` 或 `xr`。没有 `Tag` 的通用机型，`tag` 为 `inapplicable`。

`android_cli` 调用 `android emulator create --list-profiles`。它返回 `large_desktop`、`medium_desktop`、`medium_phone`、`medium_tablet`、`small_desktop`、`small_phone`。这条命令没有显示名、厂商和标签，所以这三项是 `unavailable`。`form_factor` 从预设 ID 推导，只有 `phone`、`tablet`、`desktop`。

这是短查询，没有 `Operation`。查询期间不会重读 `PATH`。

常见失败：

- `capability_unavailable`：平台不受支持，或两个工具都不可用。
- `tool_not_found`：快照里的可执行文件到调用时已经不在。
- `precondition_failed`：工具报告前提失效，例如探测之后 `JAVA_HOME` 不能用了。
- `timeout`：命令没有在时限内结束。
- `tool_output_unrecognized`：输出版本还没覆盖。`diagnostic` 里保留原始 stdout、stderr 和退出码。
- `internal`：启动或等待进程时的其他 I/O 错误。

## 已有设备

```rust
let devices = kit.list_devices().await?;
let device = kit.get_device(&id).await?;
```

`android emulator list --long` 按字符数补齐表格。显示名含有 CJK 字符时，后面的列会错位。所以列表和详情读 AVD 文件，不读这张表。

```text
<ANDROID_AVD_HOME>/<id>.ini
<id>.ini 的 path 指向实际目录/config.ini
```

`devices_list` 和 `devices_get` 的实现是 `avd_files`。它们只要求平台受支持，不要求 `android`、`emulator` 或 `adb`。AVD 根目录不存在时，列表是空数组。这表示还没有设备，不是能力错误。未支持的平台上，原因包含 `platform_not_supported`，不含 `not_implemented`。

设备 ID 来自 `<id>.ini` 的文件名，不是 `config.ini` 里的 `AvdId`。定位数据目录时：

1. 先用索引里的绝对 `path`。
2. 没有 `path` 时，用相对 Android 用户目录的 `path.rel`。
3. 不假定目录名叫 `<id>.avd`，也不假定它和索引文件相邻。

因此自定义的 `-p` 路径也能读到。结果按 AVD ID 排序。文件系统的枚举顺序不影响输出。

## 字段从哪来

索引文件提供 `id`、`ini_path`、`avd_path` 和 `target`。`config.ini` 提供：

| 键 | 字段 |
| --- | --- |
| `avd.ini.displayname` | `display_name` |
| `hw.device.name` | `profile` |
| `image.sysdir.1` | `image`，转成 `PackageId` |
| `target` | 索引里没有 target 时的备选 |
| `hw.ramSize`、`hw.cpu.ncore`、屏幕、密度、朝向、数据分区、SD 卡、堆、GPU、外框 | `hardware` |
| `fastboot.forceColdBoot` 等 | `default_boot` |
| 目录里普通文件的总字节 | `size_bytes` |

`config.ini` 不存在时，设备仍返回，配置字段为 `unavailable`。库不填默认机型或默认镜像。单个键缺失或解析不了时，对应字段为 `unavailable`，或 `HardwareConfig` 里的对应项为 `None`。指定 ID 没有索引时，`get_device` 返回 `device_not_found`。索引或数据目录损坏时，`get_device` 返回 `precondition_failed`。文件系统 I/O 失败时返回 `internal`，消息里有路径。

完整 JSON 形状见 [JSON 数据契约](../reference/json.md)。

## 损坏的条目

`list_devices()` 跳过文件名不是合法 AVD ID 的 `.ini`。它也把损坏条目从正常列表里拿开，避免一台坏设备挡住其他设备。这些条目用 `list_corrupted_devices()` 查询。每项有 `id`、`ini_path`、可选的 `avd_path`，以及 `code`：

- `invalid_index`：索引不是普通文件，或内容不是合法 UTF-8。
- `missing_path`：既没有 `path`，也没有 `path.rel`。
- `missing_directory`：索引指向的目录不存在，或不是目录。
- `unreadable_config`：`config.ini` 存在，但不是可读的 UTF-8 普通文件。

`file_operations` 打开时，`delete_device(id)` 可以清掉损坏设备的索引、数据目录和留下的日志。
