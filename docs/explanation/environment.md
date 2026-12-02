# 环境与路由

环境快照把一次领域调用需要依赖的主机、路径、工具和已安装包固定下来。领域路由只根据这份快照和 `KitConfig` 选择实现，不在操作过程中重新读取 PATH 或切换 SDK。

## 环境来源

探测首先读取当前进程环境。macOS 还启动用户的登录 shell 并读取其环境，用于覆盖 GUI 应用没有继承终端配置的场景。

PATH 的合并规则是保留进程路径顺序，再追加登录 shell 中尚未出现的目录。其他变量由当前进程优先；只在进程没有该值时采用登录 shell。公开快照只记录与 Android 和平台路径有关的变量（`PATH`、`HOME`、`XDG_DATA_HOME`、`XDG_RUNTIME_DIR`、`JAVA_HOME`、`ANDROID_*`、`SHELL`），不暴露其他进程环境。

每个记录值带有来源：

- `process_environment`：当前进程
- `login_shell`：macOS 登录 shell
- `caller_override`：`KitConfig`
- `android_cli`：Android CLI 查询
- `platform_default`：平台预设值

进程和登录 shell 对同一个 `ANDROID_*` 变量或 `JAVA_HOME` 给出不同值时，探测仍按优先级继续，但会生成 `source_conflict` 诊断。

## SDK 根目录选择

SDK 根目录使用固定优先级：

1. `KitConfig.sdk_root`
2. `ANDROID_HOME`
3. `ANDROID_SDK_ROOT`（官方已废弃，仅作兼容）
4. `android info sdk`
5. 平台默认路径

库调用官方工具时同时注入 `ANDROID_HOME` 与 `ANDROID_SDK_ROOT`，两者都指向选中的 SDK，避免工具按自己的优先级读到另一份 SDK。

选中的路径和来源分别进入 `paths.sdk_root` 与 `sdk_root_source`。所有较低优先级的不同路径都保留在冲突诊断中，因此调用方能解释“为什么使用这个 SDK”，而不需要复现库内选择逻辑。

Android CLI 从合并后的 PATH 查找。探测执行 `android --version`（当 `policy.android_cli_metrics` 为 `no_metrics` 时附带 `--no-metrics`），只有命令成功且版本可解析时才将工具标记为 `available`。服务条款或首次运行提示映射为 `tool_not_ready` 并附带执行 `<android> --version` 的 `Manual` 补救建议；缺失时附带平台对应的安装命令补救建议。`android info sdk` 失败是非致命诊断，SDK 仍可从其他来源选择。

## SDK 文件扫描与无子进程刷新

选定 SDK 后扫描以下位置：

- `emulator/source.properties` 与 emulator 可执行文件
- `platform-tools/source.properties` 与 adb
- `cmdline-tools/*/source.properties` 及对应的 sdkmanager、avdmanager
- `system-images/**/source.properties`
- `platforms/**/source.properties`
- `build-tools/**/source.properties`

`Pkg.Revision` 转换为统一的 `Revision`。部分官方包不写 `Pkg.Path`，此时从 `source.properties` 的 SDK 相对目录推导包 ID。已安装工具包、平台、构建工具和系统镜像进入 `installed_packages`，`Kit::list_installed()` 直接返回这份快照数据。缺失或元数据损坏的 SDK 工具条目自带指向 `packages_install` 的 `LibraryOperation` 补救建议。

`cmdline-tools`（`sdkmanager` 与 `avdmanager`）依赖本机 Java 17 或更高版本。环境探测与 Android CLI 版本探测并发执行 Java 探针（`java -XshowSettings:properties -version`）：

- 显式设置了 `JAVA_HOME` 时优先校验：要求路径为绝对路径、`$JAVA_HOME/bin/java` 可执行且主版本号不低于 17；目录无效、版本过低或执行失败时记录针对 `JAVA_HOME` 的 `probe_failed` 诊断。
- 未配置 `JAVA_HOME` 时从合并后的 `PATH` 查找 `java`：满足 Java 17+ 时从 `java.home` 属性推导 `JAVA_HOME`（来源记为 `platform_default`）写入快照环境；未找到、退出非零（如未装 JDK 的 macOS `/usr/bin/java` 系统桩）或版本低于 17 时，仅标记 Java 不可用，不向 `snapshot.diagnostics` 注入环境级故障诊断。
- 当 SDK 中存在多个 `cmdline-tools/*` 子目录时，分别选取版本最高的 `sdkmanager` 与 `avdmanager`。若 Java 17+ 不可用，这两个工具的状态标记为 `unavailable`（原因码 `tool_not_ready`，附带安装 Java 的 `Manual` 补救建议）。
- 调用工具时，`ToolEnvironment` 从环境快照提取最高优先级且未触发 `probe_failed` 的 `JAVA_HOME` 注入子进程；探测失败的 `JAVA_HOME` 不会被注入。
- `tools/bin` 下的旧工具单独进入 `legacy_tools`，状态为 `report_only`，不会成为任何操作的实现，并附带安装 `cmdline-tools/latest` 的补救建议。

当 `install`、`remove`、`update` 或启用 `implicit_install` 的 `create_device` 修改了本地 SDK 包后，`Kit` 会通过 `refresh_sdk_state` 在 blocking pool 上直接重扫 SDK 目录、复用快照已有的 Java 就绪结论并重算能力矩阵，无需重新派生登录 shell、Java 或 `android --version` 子进程。

探测同时扫描库数据目录下的 `plans/*.json` 持久计划日志。若某个日志记录的持有进程已退出，该条目进入 `snapshot.incomplete_plans`，并产生一条 `incomplete_plan` 诊断，供调用方展示并通过 `recover_incomplete_plans()` 统一回滚或清理。

## 主机平台与 ABI

平台差异只出现在 `platform` crate。公开 `Platform` 枚举只区分已识别的操作系统族：

- `mac_os`：Apple macOS
- `linux`：Linux
- `unsupported`：其他操作系统（含编译到 Windows 等非目标主机时）

非 macOS / Linux 主机一律记为 `unsupported`，领域能力返回 `platform_not_supported`。

平台层在运行时读取主机架构，而不是在其他 crate 中按编译目标分支。已知架构转换为 Android ABI：

- Arm64 对应 `arm64-v8a`
- x86_64 对应 `x86_64`
- 未识别架构将 ABI 标记为 `unavailable`

`Host.supported` 由运行时平台与架构共同决定：当前仅对 **macOS arm64** 与 **Linux arm64** 开放支持，`x86_64` 等未实现组合仍可完成环境探测并返回能力矩阵，但领域能力包含 `platform_not_supported`。

## 宿主机硬件虚拟化加速

环境探测同步检查宿主机虚拟化加速并将结果写入 `snapshot.acceleration`（`AccelerationStatus`）：

- **macOS**：读取 `sysctlbyname("kern.hv_support")` 探测 `Hypervisor.framework`（后端 `hvf`）
- **Linux**：打开 `/dev/kvm` 校验设备存在性与当前进程读写权限（后端 `kvm`）；区分设备不存在与权限不足，分别给出开启宿主机虚拟化/容器透传 `--device /dev/kvm` 或将当前用户加入 `kvm` 用户组的 `Manual` 补救建议

硬件加速仅门控模拟器启动（`runtime_start` 与 `runtime_start_custom`）；无 `/dev/kvm` 的构建容器仍可执行 SDK 包管理与 AVD 文件创建/编辑操作。

## 领域路由与偏好覆盖

`core` 中的 `Router` 根据环境快照、`Policy` 和 `ToolPreference` 推导每项能力的状态。默认候选为：

- 环境、能力与刷新：`platform_probe`
- 设备列表和详情：`avd_files`
- 机型目录：`avdmanager`（要求 `avdmanager`），备选 `android_cli`（要求 `android`）
- 已安装包：`installed_sdk_files`
- 运行发现与开机状态：`runtime_discovery`（要求 `adb`）
- 启动：`emulator_binary`（要求宿主机硬件加速就绪、`emulator` 与 `adb`）
- 停止：`adb_emu_kill`（要求 `adb`），备选 `android_cli`（要求 `android`）
- 远程包查询：`android_cli`（要求 `android`），备选 `sdkmanager`（要求 `sdkmanager`）
- 包安装、移除与更新：`android_cli`（要求 `android` 与 `policy.explicit_install`），备选 `sdkmanager`（要求 `sdkmanager` 与 `policy.explicit_install`）
- 创建（含自定义硬件）：`avdmanager`（要求 `avdmanager`、`emulator`、`adb` 与 `policy.file_operations`），备选 `android_cli`（要求 `android`、`emulator`、`adb`、标准 AVD 目录布局与 `policy.file_operations`）
- 删除：`avdmanager`（要求 `avdmanager` 与 `adb`），备选 `android_cli`（要求 `android`、`adb` 与标准 AVD 目录布局）
- 编辑、重命名/迁移、克隆与未完成计划恢复：`avd_files`（要求 `adb` 与 `policy.file_operations`）
- 快照列表：`avd_files`
- 快照保存与加载：`adb_emu_snapshot`（要求 `adb`）
- 快照删除：`adb_emu_snapshot`（要求 `adb`），备选 `avd_files`（要求 `policy.file_operations`）

当 `KitConfig.tool_preference.entries` 非空时，路由器以稳定排序将出现在偏好表中的候选提前（按偏好表顺序排列），未出现在偏好表中的候选保留原有相对顺序作为回退。第一个前提全部满足的候选成为能力的实现；都不满足时，能力汇总所有候选中未满足前提的 `Reason` 及各自的 `Remedy`。

## 异步边界

登录 shell、Java 探针和 Android CLI 通过统一进程执行层运行，受 `KitConfig.timeouts.command_seconds`（默认 30 秒）和进程组清理约束。平台描述、SDK 目录扫描和 `source.properties` 读取进入 Tokio blocking pool，不占用异步 worker。

`Kit::new_async()` 和 `refresh()` 使用完整异步探测。同步的 `Kit::new()` 在独立运行时完成同一条探测路径，因此同步与异步构造不会生成语义不同的快照。
