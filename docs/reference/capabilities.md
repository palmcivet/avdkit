# 能力、原因与补救

一条能力描述库里的一个操作现在能不能做。`capabilities()` 返回全部已声明能力。调用具体方法时会再检查一次。

每条能力有两种状态。

可用时，`implementation` 是这次选用的实现名：

```json
{
  "id": "devices_list",
  "state": { "state": "available", "implementation": "avd_files" }
}
```

不可用时，`reasons` 说明为什么。每条原因可以带 `remedies`，告诉调用方下一步怎么做：

```json
{
  "id": "runtime_start",
  "state": {
    "state": "unavailable",
    "reasons": [
      {
        "code": "tool_not_found",
        "message": "emulator was not found",
        "remedies": [
          {
            "message": "install the Android SDK emulator package",
            "command": "android --sdk='/sdk' sdk install emulator",
            "kind": "library_operation",
            "operation": "packages_install"
          }
        ]
      }
    ]
  }
}
```

上面的 `message` 和 `command` 只说明字段怎么嵌在一起。真实文本由当时的路径和工具决定。

原因也出现在调用失败后的 `Error.reasons` 里。错误码见 [错误](errors.md)。

## 矩阵

矩阵只记录不随某一次请求变化的条件：主机、硬件加速、工具、`explicit_install`、`file_operations`、实现顺序，以及这项能力是否已接入。

下面三项由该次操作的预检判断，不写入矩阵：

- 某台 AVD 是否已启动
- 名称是否冲突
- 这次请求指定的镜像是否已安装

预检失败返回错误。矩阵保持原样。

`Host.supported` 为假时，`environment`、`capabilities` 和 `refresh` 仍可用。其他能力为 `unavailable`，原因包含 `platform_not_supported`。

## 原因码

| 码 | 含义 | 出现在 |
| --- | --- | --- |
| `not_implemented` | 声明了入口，但当前还没有实现 | 矩阵 |
| `tool_not_found` | 找不到所需的可执行文件 | 矩阵 |
| `tool_not_ready` | 文件或环境在，但还不能用 | 矩阵和调用失败 |
| `acceleration_unavailable` | 硬件加速不可用，或没有读写权限 | 矩阵和调用失败 |
| `platform_not_supported` | 当前主机没有实现 | 矩阵 |
| `capability_unavailable` | 依赖的能力、SDK 包或策略不允许 | 矩阵和调用失败 |
| `stale_lock` | AVD 目录里残留 `.lock`，模拟器无法启动 | 调用失败 |
| `gpu_initialization_failed` | 模拟器的 GPU 初始化失败 | 调用失败 |
| `invalid_arguments` | 模拟器拒绝了启动参数或配置 | 调用失败 |
| `insufficient_disk_space` | 主机磁盘空间不够 | 调用失败 |

## `Remedy`

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `message` | 字符串 | 给人读的说明 |
| `command` | 字符串或 `null` | 可复制的 shell 命令。没有命令时为 `null` |
| `kind` | `library_operation` 或 `manual` | 下一步由谁做 |
| `operation` | 能力 ID 或 `null` | `library_operation` 时要调用的能力 |

`library_operation` 表示再调用 `operation` 指向的能力。`manual` 表示在库外完成。`command` 里的路径和参数使用 POSIX 单引号。

缺包时，`operation` 为 `packages_install`。策略关掉 `explicit_install` 或 `file_operations` 时，只有 `message`。

## 实现名

可用能力上的 `implementation`，以及 `ToolPreference.entries`，使用这些字符串：

- `platform_probe`
- `avd_files`
- `android_cli`
- `installed_sdk_files`
- `runtime_discovery`
- `emulator_binary`
- `adb_emu_kill`
- `adb_emu_snapshot`
- `sdkmanager`
- `avdmanager`

一项能力有多个实现时，默认顺序里排在前面的优先。`ToolPreference` 只能把已有实现提前。未知字符串不会让 JSON 解析失败。`KitConfig::validate` 对它返回 `invalid_input`。

`avdmanager` 允许单独的 `ANDROID_AVD_HOME`。`android_cli` 要求 AVD 位于 Android 用户目录下。它忽略单独的 `ANDROID_AVD_HOME`。

## 能力

编译计划不检查 `devices_plan_*`。执行计划时才检查。

| ID | 说明 |
| --- | --- |
| `environment` | 返回缓存的环境报告。实现为 `platform_probe` |
| `capabilities` | 返回这份矩阵。实现为 `platform_probe` |
| `refresh` | 重新探测并换掉整份快照。实现为 `platform_probe` |
| `packages_list_installed` | 返回快照里已安装的包。实现为 `installed_sdk_files` |
| `packages_list_available` | 查询远程包，并按 API、tag、ABI 过滤。默认先 `android_cli`，再 `sdkmanager` |
| `packages_install` | 安装一个 SDK 包。需要 `explicit_install`。成功后更新已安装包缓存。许可未接受且策略为 `never` 时失败 |
| `packages_remove` | 删除一个 SDK 包，并删除因此变空的父目录。需要 `explicit_install`。成功后更新已安装包缓存 |
| `packages_update` | 更新一个包，或全部已安装包。需要 `explicit_install`。成功后更新已安装包缓存。许可规则与安装相同 |
| `devices_list` | 读 AVD 索引。实现为 `avd_files` |
| `devices_get` | 读一台 AVD。实现为 `avd_files` |
| `devices_profiles` | 查询机型。默认先 `avdmanager`（含显示名），再 `android_cli`（六个预设档位） |
| `devices_plan_create` | 执行预设硬件的创建计划。`avdmanager` 需要 `avdmanager`、`emulator`、`adb` 和 `file_operations`。`android_cli` 还需要 `android` 和标准 AVD 目录 |
| `devices_plan_create_custom_hardware` | 执行带自定义硬件的创建计划。前提与 `devices_plan_create` 相同 |
| `devices_plan_edit` | 执行编辑计划。需要 `adb` 和 `file_operations`。实现为 `avd_files` |
| `devices_plan_move` | 执行改名或挪目录的计划。前提和实现与编辑相同 |
| `devices_plan_duplicate` | 执行复制计划。前提和实现与编辑相同 |
| `devices_delete` | 删除一台设备。`avdmanager` 需要 `avdmanager` 和 `adb`。`android_cli` 需要 `android`、`adb` 和标准 AVD 目录 |
| `runtime_running` | 列出已启动实例。实现为 `runtime_discovery`，需要 `adb` |
| `runtime_boot_status` | 返回 `offline`、`booting`、`ready` 或 `stuck`。需要 `adb` |
| `runtime_start` | 用默认 `StartOptions` 启动。需要硬件加速、`emulator` 和 `adb` |
| `runtime_start_custom` | 用非默认 `StartOptions` 启动。前提与 `runtime_start` 相同 |
| `runtime_stop` | 停止一台 AVD 的已启动实例。默认先 `adb_emu_kill`，再 `android_cli` |
| `runtime_stop_all` | 停止全部已启动实例。默认顺序与 `runtime_stop` 相同 |
| `runtime_logs` | 返回模拟器日志路径和截断后的尾部。实现为 `avd_files` |
| `snapshots_list` | 扫描 `snapshots/` 并给出体积。实现为 `avd_files` |
| `snapshots_save` | 保存命名快照。目标只能有一个已连上 adb 的实例，且开机已完成 |
| `snapshots_load` | 加载命名快照。目标只能有一个已连上 adb 的实例 |
| `snapshots_delete` | 删除命名快照。默认 `adb_emu_snapshot`。文件实现还要 `file_operations` |
