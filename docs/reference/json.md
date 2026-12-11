# JSON 数据契约

`model` 中的公开类型都可以序列化。Rust API、计划日志、环境快照以及 UniFFI 边界上的未知变体负载共用这一套 JSON。字段名一律 `snake_case`。

本节给出 `EnvironmentReport`、`Device`、`Plan`、`Event`、`OperationResult` 的形状。错误对象见[错误](errors.md)，能力标识与原因码的含义见[能力、原因与补救](capabilities.md)。

## 约定

- 路径（`PathBuf`）是 JSON 字符串。
- `AvdId`、`ProfileId`、`Serial`、`SnapshotId` 是 JSON 字符串。反序列化会重新走构造器校验：空串失败；`AvdId` 不能是 `.`、`..`，也不能含 `/` 或 `\`；`SnapshotId` 不能以 `.` 或 `-` 开头，也不能含空白、控制字符、`/`、`\`、`"`、`'` 或 `;`。
- `Option<T>` 写成值或 `null`。例外：`IncompletePlan.backup_root` 为 `null` 时省略该键，缺键反序列化为 `null`。
- 下列位置在键缺失时使用默认值：`EnvironmentSnapshot.incomplete_plans`（空数组）、`Device.hardware`（全部覆盖项为 `null`）、`StartOptions`（未给出的布尔字段为 `false`，`snapshot` 为 `null`）。`HardwareConfig` 一旦作为对象出现，十一个键都必须在场。
- 整数与布尔值使用 JSON 数字和布尔值。`Event::Progress.ratio` 是 `0` 到 `1` 的数字，或表示不确定进度的 `null`。
- 会随工具或操作增长的枚举标注 `#[non_exhaustive]`。JSON 只列出当前变体；Rust 反序列化遇到未知标签会失败。Swift 对 `Event` 与 `OperationResult` 把整段 JSON 放进 `unknown`，见 [Swift 绑定](../guide/swift.md)。

枚举有三种写法：

| 写法 | 用途 | 示例 |
| --- | --- | --- |
| 字符串 | 封闭或可扩展的单元枚举 | `"mac_os"`、`"create_device"` |
| `"kind"` 内部标签 | 带负载的结果、事件、计划意图 | `{ "kind": "device_stopped", "id": "phone_one" }` |
| `"state"` 内部标签 | `Field` 与能力状态 | `{ "state": "present", "value": "..." }` |

## `Field`

工具没有统一提供的信息用三态字段，而不是 `null` 或空串。语义见[核心概念](../guide/concepts.md)。

```json
{ "state": "present", "value": "arm64-v8a" }
```

```json
{ "state": "unavailable" }
```

```json
{ "state": "inapplicable" }
```

`value` 的类型随字段变化：字符串、数字、路径、`PackageId` 或另一个枚举。

## 标识符、版本与包

`PackageId` 是结构化对象，不是分号路径。系统镜像的 `api` 不带 `android-` 前缀；路径渲染时再补上。

| 字段 | JSON |
| --- | --- |
| `kind` | `system_image`、`platform`、`build_tools`、`emulator`、`platform_tools`、`command_line_tools`、`other` |
| `api` | 字符串或 `null`。系统镜像、平台、构建工具必填 |
| `tag` | 字符串或 `null`。系统镜像必填 |
| `abi` | 字符串或 `null`。系统镜像必填 |
| `qualifier` | 剩余路径后缀，或 `null`。`other` 必填 |

```json
{
  "kind": "system_image",
  "api": "36",
  "tag": "google_apis",
  "abi": "arm64-v8a",
  "qualifier": null
}
```

`Revision` 是对象：`components` 为去掉末尾无效 `0` 后的数字数组，`suffix` 为第一个 `-` 之后的文本或 `null`。空的 `suffix` 反序列化后变成 `null`。

`Package`：

| 字段 | JSON |
| --- | --- |
| `id` | `PackageId` |
| `revision` | `Field<Revision>` |
| `installed` | 布尔值 |

## `EnvironmentReport`

`environment()` 与 `refresh()` 返回同一份探测得到的快照和能力矩阵。

| 字段 | JSON |
| --- | --- |
| `snapshot` | `EnvironmentSnapshot` |
| `capabilities` | `CapabilityMatrix` |

### `EnvironmentSnapshot`

| 字段 | JSON |
| --- | --- |
| `host` | `Host` |
| `acceleration` | `AccelerationStatus` |
| `paths` | `PlatformPaths` |
| `sdk_root_source` | `ValueSource` |
| `environment` | `EnvironmentValue` 数组 |
| `tools` | `ToolStatus` 数组 |
| `legacy_tools` | 只报告、不参与路由的 `ToolStatus` 数组 |
| `installed_packages` | `Package` 数组 |
| `incomplete_plans` | `IncompletePlan` 数组；缺键视为 `[]` |
| `diagnostics` | `EnvironmentDiagnostic` 数组 |

`Host`：

| 字段 | JSON |
| --- | --- |
| `platform` | `mac_os`、`linux`、`unsupported` |
| `architecture` | `arm64`、`x86_64`、`other` |
| `android_abi` | `Field<String>`，例如 `arm64-v8a` |
| `supported` | 当前平台与架构是否有实现 |

`AccelerationStatus`：

| 字段 | JSON |
| --- | --- |
| `backend` | `hvf`、`kvm`，或未知时 `null` |
| `available` | 布尔值 |
| `reasons` | `Reason` 数组。可用时为空 |

`PlatformPaths` 的五个字段都是路径字符串：`sdk_root`、`user_root`、`avd_root`、`runtime_root`、`data_root`。

`ValueSource`：`caller_override`、`process_environment`、`login_shell`、`android_cli`、`platform_default`。

`EnvironmentValue`：`name`、`value` 为字符串，`source` 为 `ValueSource`。

`ToolStatus`：

| 字段 | JSON |
| --- | --- |
| `name` | 可执行文件名 |
| `path` | 路径或 `null` |
| `version` | `Field<Revision>` |
| `state` | `missing`、`available`、`unavailable`、`report_only` |
| `source` | `search_path`、`sdk_package`、`legacy_tools_bin`，或 `null` |
| `package` | 提供该可执行文件的 `Package`，或 `null` |
| `reasons` | `Reason` 数组 |
| `diagnostic` | `Diagnostic` 或 `null`。字段与[错误](errors.md)中的诊断相同：`command`、`stdout`、`stderr`、`exit_status` |

`EnvironmentDiagnostic`：

| 字段 | JSON |
| --- | --- |
| `code` | `source_conflict`、`probe_failed`、`incomplete_plan` |
| `message` | 字符串 |
| `values` | 相关的 `EnvironmentValue` 数组 |

### 能力矩阵

`CapabilityMatrix` 只有 `capabilities` 数组，顺序与声明顺序一致。每一项是 `{ "id", "state" }`。`state` 自己也用 `state` 作标签，因此可用与不可用嵌套两层：

```json
{
  "id": "environment",
  "state": {
    "state": "available",
    "implementation": "platform_probe"
  }
}
```

```json
{
  "id": "runtime_start",
  "state": {
    "state": "unavailable",
    "reasons": [
      {
        "code": "not_implemented",
        "message": "this operation is not implemented yet",
        "remedies": []
      }
    ]
  }
}
```

`Reason` 含 `code`、`message`、`remedies`。`Remedy` 含 `message`、`command`（字符串或 `null`）、`kind`（`library_operation` 或 `manual`）、`operation`（能力 ID 或 `null`）。标识与原因码见[能力、原因与补救](capabilities.md)。

## `Device`

| 字段 | JSON |
| --- | --- |
| `id` | `AvdId` |
| `ini_path` | 索引文件路径 |
| `avd_path` | `.avd` 目录路径 |
| `display_name` | `Field<String>` |
| `profile` | `Field<ProfileId>` |
| `image` | `Field<PackageId>` |
| `target` | `Field<String>` |
| `hardware` | `HardwareConfig`。缺键时为全部 `null` |
| `default_boot` | `Field`，值为 `quick` 或 `cold` |
| `size_bytes` | `Field<u64>`，`.avd` 目录字节数 |

`HardwareConfig` 的覆盖项未设置时为 `null`：

| 字段 | JSON |
| --- | --- |
| `ram_mib`、`cpu_count` | 数字或 `null`。出现时必须大于 0 |
| `screen_width`、`screen_height`、`screen_density` | 数字或 `null`。出现时必须大于 0 |
| `orientation` | `portrait`、`landscape` 或 `null` |
| `storage_mib`、`vm_heap_mib` | 数字或 `null`。出现时必须大于 0 |
| `sdcard_mib` | 数字或 `null`。`0` 表示禁用 SD 卡 |
| `gpu_mode` | `auto`、`host`、`software`、`off` 或 `null` |
| `device_frame` | 布尔值或 `null` |

## `Plan`

计划可以跨进程保存后再执行。工具参数和临时路径不在这份 JSON 里；执行时从 `intent` 重新编译，并核对 `id`、`kind`、内置步骤的顺序、步骤 `id`、`kind` 和补偿是否存在。`description` 只用于展示。行为见[组合计划](../guide/plans.md)。

| 字段 | JSON |
| --- | --- |
| `id` | 字符串。编译器当前写 `create:<avd>`、`edit:<avd>`、`move:<avd>`、`duplicate:<source>-><target>` |
| `kind` | `create_device`、`edit_device`、`move_device`、`duplicate_device` |
| `intent` | 带 `kind` 标签的 `PlanIntent` |
| `steps` | `PlanStep` 数组 |

`PlanStep`：`id`、`kind`（`tool_call`、`file_rewrite`、`caller_custom`）、`description`、`compensation`。补偿是 `{ "description": "..." }` 或 `null`。`caller_custom` 步骤的补偿必须为 `null`。

`intent.kind` 与计划的 `kind` 使用同一组名字，负载是对应草稿：

| `kind` | `draft` |
| --- | --- |
| `create_device` | `id`、`profile`、`image`、`display_name`（字符串或 `null`）、`hardware` |
| `edit_device` | `id`、`display_name`（字符串或 `null`）、`hardware`、`default_boot`（`quick`、`cold` 或 `null`） |
| `move_device` | `id`、`new_id`（`AvdId` 或 `null`）、`target_directory`（路径或 `null`） |
| `duplicate_device` | `source_id`、`target_id`、`display_name`（字符串或 `null`） |

```json
{
  "id": "create:phone_one",
  "kind": "create_device",
  "intent": {
    "kind": "create_device",
    "draft": {
      "id": "phone_one",
      "profile": "medium_phone",
      "image": {
        "kind": "system_image",
        "api": "36",
        "tag": "google_apis",
        "abi": "arm64-v8a",
        "qualifier": null
      },
      "display_name": "Phone One",
      "hardware": {
        "ram_mib": null,
        "cpu_count": null,
        "screen_width": null,
        "screen_height": null,
        "screen_density": null,
        "orientation": null,
        "storage_mib": null,
        "sdcard_mib": null,
        "vm_heap_mib": null,
        "gpu_mode": null,
        "device_frame": null
      }
    }
  },
  "steps": [
    {
      "id": "create",
      "kind": "tool_call",
      "description": "create an AVD from profile medium_phone",
      "compensation": {
        "description": "remove the newly created AVD"
      }
    }
  ]
}
```

### `IncompletePlan`

中断计划写在库数据目录的计划日志里，并出现在 `snapshot.incomplete_plans`。

| 字段 | JSON |
| --- | --- |
| `operation_id` | 字符串 |
| `owner_pid` | 数字 |
| `plan_id` | 字符串 |
| `kind` | 与 `Plan.kind` 相同 |
| `intent` | `PlanIntent` |
| `completed_steps` | 已完成步骤 `id` 的字符串数组 |
| `backup_root` | 路径。没有备份时省略该键 |

## `Event`

长任务的增量事件。标签字段是 `kind`。

| `kind` | 其余字段 |
| --- | --- |
| `step_started` | `step`、`message` |
| `step_finished` | `step`、`message` |
| `compensation_started` | `step`、`message` |
| `compensation_finished` | `step`、`succeeded`、`message` |
| `progress` | `ratio`：数字或 `null` |
| `log` | `stream`（`stdout` 或 `stderr`）、`line`（去掉行尾换行） |
| `warning` | `message` |

```json
{ "kind": "log", "stream": "stderr", "line": "waiting for boot" }
```

```json
{ "kind": "progress", "ratio": null }
```

## `OperationResult`

长任务成功结束时的唯一结果。标签字段是 `kind`。

| `kind` | 其余字段 |
| --- | --- |
| `package_installed` | `package`：`PackageId` |
| `package_removed` | `package`：`PackageId` |
| `packages_updated` | `package`：指定包，或更新全部时为 `null` |
| `device_deleted` | `id` |
| `device_started` | `instance`：`RunningInstance` |
| `device_stopped` | `id` |
| `devices_stopped` | `ids`：`AvdId` 数组，无运行实例时为空数组 |
| `plan_completed` | `plan_id` |
| `plans_recovered` | `operation_ids`：字符串数组 |
| `snapshot_saved` | `id`、`snapshot` |
| `snapshot_loaded` | `id`、`snapshot` |
| `snapshot_deleted` | `id`、`snapshot` |

`RunningInstance`：`id` 为 `AvdId`，`serial` 为 `Field<Serial>`，`pid` 为 `Field<u32>`。

```json
{
  "kind": "snapshot_saved",
  "id": "phone_one",
  "snapshot": "ci_ready"
}
```

```json
{
  "kind": "device_started",
  "instance": {
    "id": "phone_one",
    "serial": { "state": "present", "value": "emulator-5554" },
    "pid": { "state": "present", "value": 12041 }
  }
}
```

## 同一契约下的其他记录

下列类型使用同一套字段命名、`Field` 和枚举规则，随查询结果序列化。

| 类型 | 字段 |
| --- | --- |
| `Profile` | `id`；`display_name`、`oem`、`tag` 为 `Field<String>`；`form_factor` 为 `Field`，值为 `phone`、`tablet`、`foldable`、`tv`、`wear`、`automotive`、`desktop`、`xr` |
| `CorruptedDevice` | `id`、`ini_path`、`avd_path`（`Field`，值为路径）、`code`（`invalid_index`、`missing_path`、`missing_directory`、`unreadable_config`）、`message` |
| `Snapshot` | `id`；`size_bytes` 为 `Field<u64>` |
| `StartOptions` | `cold`、`no_snapshot_save`、`wipe_data`、`headless`、`multi_instance` 为布尔值；`snapshot` 为 `SnapshotId` 或 `null`。缺键按 `false` / `null` 填充 |
| `EmulatorLogs` | `id`；`stdout_path`、`stderr_path` 为 `Field`（路径）；`stdout_tail`、`stderr_tail` 为 `Field<String>` |
| `BootStatus` | 字符串：`offline`、`booting`、`ready`、`stuck` |
