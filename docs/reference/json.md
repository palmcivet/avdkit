# JSON 数据契约

字段名是 `snake_case`。Rust API、计划日志和 Swift 绑定使用同一套 JSON。按类型名查阅。字段的含义以 `model` 里该字段的文档为准。

## 标签

单元枚举写成字符串，例如 `"mac_os"`。带负载的结果、事件和计划意图用 `kind` 作标签。`Field` 和能力状态用 `state` 作标签。

```json
{ "state": "present", "value": "arm64-v8a" }
```

```json
{ "state": "unavailable" }
```

```json
{ "state": "inapplicable" }
```

`present` 的值可信。`unavailable` 表示当前工具没有提供。`inapplicable` 表示这个字段在该对象上不适用。不用 `null` 或空字符串表示这三种情况。

能力项的 `state` 里面再嵌一层 `state`。

```json
{
  "id": "environment",
  "state": { "state": "available", "implementation": "platform_probe" }
}
```

会增加变体的枚举，Rust 遇到未知标签会反序列化失败。Swift 对 `Event` 和 `OperationResult` 把整段 JSON 放进 `unknown`，见 [Swift 绑定](../guide/swift.md)。

## 标识符

标识符是 JSON 字符串。反序列化会再走构造检查。空字符串失败。

### `AvdId`

不能是 `.` 或 `..`。不能含 `/` 或 `\`。

### `ProfileId`

只拒绝空字符串。

### `Serial`

只拒绝空字符串。

### `SnapshotId`

不能以 `.` 或 `-` 开头。不能含空白、控制字符、`/`、`\`、`"`、`'` 或 `;`。

### `PackageId`

对象，不是分号路径。系统镜像的 `api` 不带 `android-` 前缀。渲染成路径时再补上。

| 字段 | 类型 |
| --- | --- |
| `kind` | `system_image`、`platform`、`build_tools`、`emulator`、`platform_tools`、`command_line_tools`、`other` |
| `api` | 字符串或 `null` |
| `tag` | 字符串或 `null` |
| `abi` | 字符串或 `null` |
| `qualifier` | 字符串或 `null` |

系统镜像必须有 `api`、`tag` 和 `abi`。平台和构建工具必须有 `api`。`other` 必须有 `qualifier`。`kind` 为 `emulator`、`platform_tools` 或 `command_line_tools` 时，不要求 `api`、`tag`、`abi`。

### `Revision`

| 字段 | 类型 |
| --- | --- |
| `components` | 数字数组 |
| `suffix` | 字符串或 `null` |

`components` 会去掉末尾无意义的 `0`，但至少留一个数。空的 `suffix` 变成 `null`。

### `Package`

| 字段 | 类型 |
| --- | --- |
| `id` | `PackageId` |
| `revision` | `Field<Revision>` |
| `installed` | 布尔值 |

## 环境

### `EnvironmentReport`

| 字段 | 类型 |
| --- | --- |
| `snapshot` | `EnvironmentSnapshot` |
| `capabilities` | `CapabilityMatrix` |

`environment()` 和 `refresh()` 都返回这个类型。

### `EnvironmentSnapshot`

| 字段 | 类型 |
| --- | --- |
| `host` | `Host` |
| `acceleration` | `AccelerationStatus` |
| `paths` | `PlatformPaths` |
| `sdk_root_source` | `ValueSource` |
| `environment` | `EnvironmentValue` 数组 |
| `tools` | `ToolStatus` 数组 |
| `legacy_tools` | `ToolStatus` 数组 |
| `installed_packages` | `Package` 数组 |
| `incomplete_plans` | `IncompletePlan` 数组 |
| `diagnostics` | `EnvironmentDiagnostic` 数组 |

`incomplete_plans` 缺键视为 `[]`。`legacy_tools` 只报告，不参与选择实现。

### `Host`

| 字段 | 类型 |
| --- | --- |
| `platform` | `mac_os`、`linux`、`unsupported` |
| `architecture` | `arm64`、`x86_64`、`other` |
| `android_abi` | `Field<String>` |
| `supported` | 布尔值 |

### `AccelerationStatus`

| 字段 | 类型 |
| --- | --- |
| `backend` | `hvf`、`kvm` 或 `null` |
| `available` | 布尔值 |
| `reasons` | `Reason` 数组 |

`available` 为真时，`reasons` 为空数组。

### `PlatformPaths`

五个字段都是路径字符串：`sdk_root`、`user_root`、`avd_root`、`runtime_root`、`data_root`。

### `ValueSource`

`caller_override`、`process_environment`、`login_shell`、`android_cli`、`platform_default`。

### `EnvironmentValue`

| 字段 | 类型 |
| --- | --- |
| `name` | 字符串 |
| `value` | 字符串 |
| `source` | `ValueSource` |

### `ToolStatus`

| 字段 | 类型 |
| --- | --- |
| `name` | 字符串 |
| `path` | 路径或 `null` |
| `version` | `Field<Revision>` |
| `state` | `missing`、`available`、`unavailable`、`report_only` |
| `source` | `search_path`、`sdk_package`、`legacy_tools_bin` 或 `null` |
| `package` | `Package` 或 `null` |
| `reasons` | `Reason` 数组 |
| `diagnostic` | `Diagnostic` 或 `null` |

### `EnvironmentDiagnostic`

| 字段 | 类型 |
| --- | --- |
| `code` | `source_conflict`、`probe_failed`、`incomplete_plan` |
| `message` | 字符串 |
| `values` | `EnvironmentValue` 数组 |

### `CapabilityMatrix`

只有 `capabilities` 数组，顺序与 `CapabilityId` 的声明顺序一致。每一项是 `id` 加嵌套的 `state`。见上面的 [标签](#标签)。

`Reason` 的字段是 `code`、`message`、`remedies`。`Remedy` 见 [能力、原因与补救](capabilities.md#remedy)。

## 设备

### `Device`

| 字段 | 类型 |
| --- | --- |
| `id` | `AvdId` |
| `ini_path` | 路径 |
| `avd_path` | 路径 |
| `display_name` | `Field<String>` |
| `profile` | `Field<ProfileId>` |
| `image` | `Field<PackageId>` |
| `target` | `Field<String>` |
| `hardware` | `HardwareConfig` |
| `default_boot` | `Field<DefaultBootMode>` |
| `size_bytes` | `Field<u64>` |

`hardware` 缺键时，全部覆盖项为 `null`。`default_boot` 的值是 `quick` 或 `cold`。`size_bytes` 是 `.avd` 目录的字节数。

### `HardwareConfig`

对象出现时，下面每个键都要在。未给出的覆盖项为 `null`。

| 字段 | 类型 |
| --- | --- |
| `ram_mib` | 数字或 `null` |
| `cpu_count` | 数字或 `null` |
| `screen_width` | 数字或 `null` |
| `screen_height` | 数字或 `null` |
| `screen_density` | 数字或 `null` |
| `orientation` | `portrait`、`landscape` 或 `null` |
| `storage_mib` | 数字或 `null` |
| `sdcard_mib` | 数字或 `null` |
| `vm_heap_mib` | 数字或 `null` |
| `gpu_mode` | `auto`、`host`、`software`、`off` 或 `null` |
| `device_frame` | 布尔值或 `null` |

数值覆盖项给出时必须大于 `0`。`sdcard_mib` 允许 `0`，表示禁用 SD 卡。`validate` 拒绝不合法的数值，返回 `invalid_input`。

### `Profile`

| 字段 | 类型 |
| --- | --- |
| `id` | `ProfileId` |
| `display_name` | `Field<String>` |
| `oem` | `Field<String>` |
| `tag` | `Field<String>` |
| `form_factor` | `Field<FormFactor>` |

`form_factor` 的值是 `phone`、`tablet`、`foldable`、`tv`、`wear`、`automotive`、`desktop`、`xr`。

### `CorruptedDevice`

| 字段 | 类型 |
| --- | --- |
| `id` | `AvdId` |
| `ini_path` | 路径 |
| `avd_path` | `Field`，值为路径 |
| `code` | `invalid_index`、`missing_path`、`missing_directory`、`unreadable_config` |
| `message` | 字符串 |

### `Snapshot`

| 字段 | 类型 |
| --- | --- |
| `id` | `SnapshotId` |
| `size_bytes` | `Field<u64>` |

### `EmulatorLogs`

| 字段 | 类型 |
| --- | --- |
| `id` | `AvdId` |
| `stdout_path` | `Field`，值为路径 |
| `stderr_path` | `Field`，值为路径 |
| `stdout_tail` | `Field<String>` |
| `stderr_tail` | `Field<String>` |

### `RunningInstance`

| 字段 | 类型 |
| --- | --- |
| `id` | `AvdId` |
| `serial` | `Field<Serial>` |
| `pid` | `Field<u32>` |

### `BootStatus`

`offline`、`booting`、`ready`、`stuck`。

## 计划

### `Plan`

计划 JSON 不含工具参数和临时路径。执行时从 `intent` 重新编译，并检查结构。

必须一致的部分是 `id`、`kind`、内置步骤的顺序，以及每步的 `id`、`kind` 和是否有补偿。`description` 只给人看，不参与检查。内置步骤必须在前。后面可以追加 `caller_custom` 步骤。追加步骤的 `id` 不能为空，不能与已有步骤重复，补偿必须是 `null`。

当前编译出的 `id` 形如 `create:<avd>`、`edit:<avd>`、`move:<avd>`、`duplicate:<source>-><target>`。

| 字段 | 类型 |
| --- | --- |
| `id` | 字符串 |
| `kind` | `create_device`、`edit_device`、`move_device`、`duplicate_device` |
| `intent` | `PlanIntent` |
| `steps` | `PlanStep` 数组 |

`PlanStep` 的字段是 `id`、`kind`、`description`、`compensation`。`kind` 是 `tool_call`、`file_rewrite` 或 `caller_custom`。补偿是 `{ "description": "..." }` 或 `null`。

`intent` 用同一个 `kind`，负载是 `draft`：

| `kind` | `draft` 的字段 |
| --- | --- |
| `create_device` | `id`、`profile`、`image`、`display_name`、`hardware` |
| `edit_device` | `id`、`display_name`、`hardware`、`default_boot` |
| `move_device` | `id`、`new_id`、`target_directory` |
| `duplicate_device` | `source_id`、`target_id`、`display_name` |

`display_name`、`new_id`、`target_directory`、`default_boot` 可以是 `null`。步骤怎么执行见 [组合计划](../guide/plans.md)。

### `IncompletePlan`

出现在 `snapshot.incomplete_plans`。

| 字段 | 类型 |
| --- | --- |
| `operation_id` | 字符串 |
| `owner_pid` | 数字 |
| `plan_id` | 字符串 |
| `kind` | 与 `Plan.kind` 相同 |
| `intent` | `PlanIntent` |
| `completed_steps` | 字符串数组 |
| `backup_root` | 路径 |

`backup_root` 缺键视为 `null`。值为 `null` 时，序列化省略这个键。

## 事件和结果

### `Event`

标签字段是 `kind`。

| `kind` | 其余字段 |
| --- | --- |
| `step_started` | `step`、`message` |
| `step_finished` | `step`、`message` |
| `compensation_started` | `step`、`message` |
| `compensation_finished` | `step`、`succeeded`、`message` |
| `progress` | `ratio` |
| `log` | `stream`、`line` |
| `warning` | `message` |

`ratio` 表示 `0` 到 `1` 的进度。`null` 表示进度未知。`stream` 是 `stdout` 或 `stderr`。`line` 不含行尾换行。

### `OperationResult`

标签字段是 `kind`。

| `kind` | 其余字段 |
| --- | --- |
| `package_installed` | `package`：`PackageId` |
| `package_removed` | `package`：`PackageId` |
| `packages_updated` | `package`：`PackageId` 或 `null` |
| `device_deleted` | `id` |
| `device_started` | `instance`：`RunningInstance` |
| `device_stopped` | `id` |
| `devices_stopped` | `ids`：`AvdId` 数组 |
| `plan_completed` | `plan_id` |
| `plans_recovered` | `operation_ids`：字符串数组 |
| `snapshot_saved` | `id`、`snapshot` |
| `snapshot_loaded` | `id`、`snapshot` |
| `snapshot_deleted` | `id`、`snapshot` |

`packages_updated.package` 为 `null` 时，表示更新全部已安装包。`devices_stopped.ids` 在没有实例时为 `[]`。

## 配置

反序列化不套用 Rust 的 `Default`，除非下面写明缺键规则。不合法的值由 `validate` 返回 `invalid_input`。

### `KitConfig`

| 字段 | 类型 |
| --- | --- |
| `sdk_root` | 路径或 `null` |
| `policy` | `Policy` |
| `tool_preference` | `ToolPreference` |
| `timeouts` | `Timeouts` |
| `backup_dir` | 路径或 `null` |

五个键都要在。`backup_dir` 给出时必须是绝对路径，不能是文件系统根，也不能含 `.` 或 `..`。

### `Policy`

| 字段 | 类型 |
| --- | --- |
| `implicit_install` | 布尔值 |
| `explicit_install` | 布尔值 |
| `license_acceptance` | `never` 或 `allow` |
| `file_operations` | 布尔值 |
| `android_cli_metrics` | `inherit` 或 `no_metrics` |

五个键都要在。

### `ToolPreference`

| 字段 | 类型 |
| --- | --- |
| `entries` | 实现名字符串的数组 |

合法名字见 [实现名](capabilities.md#实现名)。

### `Timeouts`

值是秒。`null` 表示用库内默认时长。`0` 不合法。

| 字段 | 缺键 |
| --- | --- |
| `command_seconds` | 键必须在，值可以是 `null` |
| `boot_seconds` | 可缺，视为 `null` |
| `stop_seconds` | 可缺，视为 `null` |
| `snapshot_seconds` | 可缺，视为 `null` |
| `package_seconds` | 可缺，视为 `null` |

### `StartOptions`

缺键时，布尔字段为 `false`，`snapshot` 为 `null`。

| 字段 | 类型 |
| --- | --- |
| `cold` | 布尔值 |
| `no_snapshot_save` | 布尔值 |
| `snapshot` | `SnapshotId` 或 `null` |
| `wipe_data` | 布尔值 |
| `headless` | 布尔值 |
| `multi_instance` | 布尔值 |

`wipe_data` 和 `multi_instance` 不能同时为真。

### `PackageFilter`

五个键都要在。

| 字段 | 类型 |
| --- | --- |
| `kind` | `PackageKind` 或 `null` |
| `api` | 字符串或 `null` |
| `tag` | 字符串或 `null` |
| `abi` | 字符串或 `null` |
| `all_abis` | 布尔值 |

`all_abis` 为 `false` 且 `abi` 为 `null` 时，系统镜像默认只保留主机 ABI。
