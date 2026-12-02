# 能力、原因与补救

`capabilities()` 返回所有已声明能力，而不只是当前可用项。每项带有选中的实现名，或一组结构化原因（`Reason`）和可执行补救建议（`Remedy`）。调用具体方法时仍会再次检查能力。

能力矩阵使用平台支持状态、宿主机硬件加速状态、工具状态与版本、调用方策略（`explicit_install`、`file_operations`）、路由偏好（`tool_preference`）以及实现接入状态。AVD 是否运行、名称是否冲突、某次创建请求指定的镜像是否已安装等请求级动态条件不进入矩阵，由具体操作的预检判断。

## 原因码与补救（`Remedy`）

| 原因码 | 含义 |
| --- | --- |
| `not_implemented` | 库声明了入口或配置路径，但当前工具链尚不支持 |
| `tool_not_found` | 所需可执行文件不存在 |
| `tool_not_ready` | 可执行文件或环境存在，但尚未就绪（如首次运行条款、包元数据损坏、许可未接受） |
| `acceleration_unavailable` | 宿主机硬件虚拟化加速（macOS `HVF` 或 Linux `/dev/kvm`）不可用或无读写权限 |
| `platform_not_supported` | 当前主机平台没有实现 |
| `capability_unavailable` | 依赖的更底层能力、SDK 包或策略权限不可用 |
| `stale_lock` | AVD 目录中残留的 `.lock` 文件阻止了模拟器启动 |
| `gpu_initialization_failed` | 模拟器 GPU 或显示后端初始化失败 |
| `invalid_arguments` | 模拟器拒绝了无效的命令行或配置参数 |
| `insufficient_disk_space` | 宿主机文件系统剩余空间不足 |

每个 `Reason` 包含 `remedies: Vec<Remedy>`。`Remedy` 通过 `kind`（`RemedyKind`）区分补救方式：

- `library_operation`：可通过调用另一项库能力完成补救，`operation` 字段给出对应的 `CapabilityId`（例如 `packages_install`），`command` 给出等价的已转义命令供界面展示。
- `manual`：需要在库外或通过修改配置完成（例如安装 `android` CLI、在终端完成首次运行条款确认、接受 SDK 许可哈希、调整 `ANDROID_AVD_HOME` 或开启策略开关）。

典型场景生成的补救建议：

| 场景 | 原因码 | `RemedyKind` | `operation` | `command` 示例 |
| --- | --- | --- | --- | --- |
| 缺少 `android` CLI | `tool_not_found` | `manual` | `None` | macOS 为 `brew install --cask android-cli`；Linux arm64 为 `curl -fsSL https://dl.google.com/android/cli/latest/linux_arm64/install.sh \| bash` |
| `android` 未完成首次运行 | `tool_not_ready` | `manual` | `None` | `<android> --version` |
| 缺少或损坏 `emulator` / `adb` / `sdkmanager` / `avdmanager` | `tool_not_found` / `tool_not_ready` | `library_operation` | `packages_install` | `android --sdk=<SDK> sdk install emulator`（或 `platform-tools`、`cmdline-tools/latest`） |
| 已安装 `cmdline-tools` 但缺少 Java 17+ | `tool_not_ready` | `manual` | `None` | macOS 为 `brew install --cask temurin`；Linux 按本机包管理器与当前权限生成（如 `sudo apt-get update && sudo apt-get install -y openjdk-17-jdk-headless`） |
| Linux `/dev/kvm` 无读写权限 | `acceleration_unavailable` | `manual` | `None` | `sudo usermod -aG kvm "$(id -un)"` |
| Linux `/dev/kvm` 缺失或 macOS `HVF` 不可用 | `acceleration_unavailable` | `manual` | `None` | `None`（提示开启宿主机虚拟化或容器透传 `--device /dev/kvm`） |
| 仅存在已废弃的 `tools/bin` | `tool_not_ready` | `library_operation` | `packages_install` | `android --sdk=<SDK> sdk install cmdline-tools/latest` |
| 创建或启动设备缺少目标系统镜像 | `capability_unavailable` | `library_operation` | `packages_install` | `android --sdk=<SDK> sdk install system-images/...` |
| 模拟器因残留锁冲突启动失败 | `stale_lock` | `manual` | `None` | `find <AVD_DIR> -name '*.lock' -delete` |
| 模拟器因 GPU 初始化失败退出或卡死 | `gpu_initialization_failed` | `library_operation` / `manual` | `devices_plan_edit` / `None` | `<emulator> -avd <ID> -gpu swiftshader_indirect` |
| SDK 许可未接受（`license_acceptance = never`） | `tool_not_ready` | `manual` | `None` | `mkdir -p <SDK>/licenses && printf '%s\n' <HASH> >> <SDK>/licenses/android-sdk-license` |
| Android CLI 下使用独立 `ANDROID_AVD_HOME` | `not_implemented` | `manual` | `None` | `export ANDROID_AVD_HOME=<USER_ROOT>/avd` |
| `explicit_install` 或 `file_operations` 被策略关闭 | `capability_unavailable` | `manual` | `None` | `None`（提示在 `KitConfig` 中启用对应策略） |

所有生成的 shell 命令参数均经过 POSIX 单引号安全转义（`shell_quote`），包含空格或单引号的 SDK 路径也能直接复制执行。

## 实现标识（`ImplementationId`）

路由候选与 `ToolPreference` 共享稳定的实现标识（`ImplementationId` / `KNOWN_IMPLEMENTATIONS`）：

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

## 当前能力

未支持的平台上，除 `environment`、`capabilities`、`refresh` 外的领域能力均为 `unavailable`，原因包含 `platform_not_supported`。

| ID | 当前行为 |
| --- | --- |
| `environment` | 返回缓存的环境报告，实现名 `platform_probe` |
| `capabilities` | 返回能力矩阵，实现名 `platform_probe` |
| `refresh` | 重新探测并替换快照，实现名 `platform_probe` |
| `packages_list_installed` | 返回快照中扫描到的已安装包，实现名 `installed_sdk_files` |
| `packages_list_available` | 查询远程可安装包并按 API / tag / ABI 过滤，默认优先 `android_cli`，备选 `sdkmanager` |
| `packages_install` | 要求 `policy.explicit_install`，许可检查后安装 SDK 包、报告进度并刷新缓存的 SDK 状态，默认优先 `android_cli`，备选 `sdkmanager` |
| `packages_remove` | 要求 `policy.explicit_install`，移除 SDK 包、清理残留空父目录并刷新缓存的 SDK 状态，默认优先 `android_cli`，备选 `sdkmanager` |
| `packages_update` | 要求 `policy.explicit_install`，许可检查后更新指定包或全部已安装包并刷新缓存的 SDK 状态，默认优先 `android_cli`，备选 `sdkmanager` |
| `devices_list` / `devices_get` | 读 AVD 文件，实现名 `avd_files` |
| `devices_profiles` | 默认优先 `avdmanager`（完整机型目录与显示名），备选 `android_cli`（六个预设档位） |
| `devices_plan_create` | 执行预设硬件创建计划，默认优先 `avdmanager`（要求 `avdmanager`、`emulator`、`adb` 与 `policy.file_operations`，支持独立 `ANDROID_AVD_HOME`），备选 `android_cli`（额外要求标准 AVD 目录布局）；编译计划本身不检查此能力 |
| `devices_plan_create_custom_hardware` | 执行自定义硬件创建计划，候选与前提同 `devices_plan_create` |
| `devices_plan_edit` | 执行设备配置编辑计划，要求 `adb` 与 `policy.file_operations`，实现名 `avd_files` |
| `devices_plan_move` | 执行设备重命名或目录迁移计划，要求 `adb` 与 `policy.file_operations`，实现名 `avd_files` |
| `devices_plan_duplicate` | 执行设备克隆计划，要求 `adb` 与 `policy.file_operations`，实现名 `avd_files` |
| `devices_delete` | 删除设备，默认优先 `avdmanager`（要求 `avdmanager` 与 `adb`），备选 `android_cli`（要求 `android`、`adb` 与标准 AVD 目录布局） |
| `runtime_running` | `adb` 与发现文件组合查询，实现名 `runtime_discovery` |
| `runtime_boot_status` | 开机探测（区分 `offline`、`booting`、`ready`、`stuck`），实现名 `runtime_discovery` |
| `runtime_start` | 预设参数启动 emulator（要求硬件加速就绪、`emulator` 与 `adb`），实现名 `emulator_binary` |
| `runtime_start_custom` | 自定义选项（`cold`、`no_snapshot_save`、`snapshot`、`wipe_data`、`headless`、`multi_instance`）启动 emulator（要求硬件加速就绪、`emulator` 与 `adb`），实现名 `emulator_binary` |
| `runtime_stop` | 停止单个 AVD 的运行实例，默认优先 `adb_emu_kill`，备选 `android_cli`（可由 `tool_preference` 调整） |
| `runtime_stop_all` | 停止全部运行实例，默认优先 `adb_emu_kill`，备选 `android_cli`（可由 `tool_preference` 调整） |
| `runtime_logs` | 读取捕获的模拟器进程日志文件位置与有界尾部输出，实现名 `avd_files` |
| `snapshots_list` | 扫描 AVD `snapshots/` 目录并统计体积，实现名 `avd_files` |
| `snapshots_save` | 对已开机就绪的单实例保存命名快照，实现名 `adb_emu_snapshot` |
| `snapshots_load` | 对已连接 `adb` 的单实例加载命名快照，实现名 `adb_emu_snapshot` |
| `snapshots_delete` | 删除命名快照，默认优先 `adb_emu_snapshot`，备选要求 `policy.file_operations` 的 `avd_files`（可由 `tool_preference` 调整） |
