# 环境与路由

本文说明快照为什么在一次调用里保持不变，值按什么顺序选定，以及能力怎样选到工具。

## 快照

### 一次调用只读一份

一次 `Kit` 调用只读构造时或上次刷新时的 `EnvironmentSnapshot`。
`Router` 不在操作中途重读 `PATH`，也不改用另一份 SDK。
这样同一次创建、安装或启动不会混用两套工具。

### 登录 shell

macOS 上，GUI 进程常常继承不到终端里的环境。
所以探测还会启动用户的登录 shell，命令是 `SHELL -l -c env`。
`SHELL` 为空时用 `/bin/zsh`。
Linux 不读登录 shell。

## 值的选定

### 记下的名字

公开快照只记录这些名字：`PATH`、`HOME`、`XDG_DATA_HOME`、`XDG_RUNTIME_DIR`、`JAVA_HOME`、`ANDROID_HOME`、`ANDROID_SDK_ROOT`、`ANDROID_USER_HOME`、`ANDROID_AVD_HOME`、`SHELL`。
其他进程环境不进入快照。

来源用 `ValueSource`：

- `process_environment`：当前进程
- `login_shell`：macOS 登录 shell
- `caller_override`：`KitConfig`
- `android_cli`：`android info sdk`
- `platform_default`：平台预设路径，或从 `java.home` 推出的 `JAVA_HOME`

### 合并

子进程实际用的合并表里，同名变量以当前进程为准。
快照的 `environment` 会同时留下进程值和登录 shell 值，各自带来源。

`PATH` 单独合并。
先保留进程里的目录顺序。
再追加登录 shell 里还没有的目录。

`ANDROID_*` 或 `JAVA_HOME` 在进程和登录 shell 里不一样时，探测继续。
同时写一条 `source_conflict` 诊断。
登录 shell 失败也是诊断，不让整次探测失败。

### SDK 根目录 {#sdk-root}

按这个顺序取第一个路径：

1. `KitConfig.sdk_root`
2. `ANDROID_HOME`
3. `ANDROID_SDK_ROOT`。官方已废弃这个名字，只作兼容。
4. `android info sdk`
5. 平台默认路径

选中的路径写入 `paths.sdk_root`。
来源写入 `sdk_root_source`。
更低优先级里不同的路径留在 `source_conflict` 诊断中。
调用方因此能看出为什么用的是这一份 SDK。

之后的工具调用同时注入 `ANDROID_HOME` 和 `ANDROID_SDK_ROOT`。
两者都指向这份选中的 SDK。
官方工具就不会再按自己的顺序读到另一份。

探测阶段的 `android --version` 和 `android info sdk` 不传 `--sdk`。
这两条命令要问的就是工具自己看到的 SDK。
`android_cli_metrics` 为 `no_metrics` 时，它们才附带 `--no-metrics`。

`android --version` 成功且版本能解析，工具才标成 `available`。
服务条款或首次执行提示映射为 `tool_not_ready`，补救是再执行一次 `<android> --version`。
找不到 `android` 时，补救是平台对应的安装命令。
`android info sdk` 失败只记诊断。SDK 仍可从更高优先级或平台默认路径选出。

### 磁盘扫描

选定 SDK 之后，读取这些 `source.properties`：

- `emulator/` 和 `emulator` 可执行文件
- `platform-tools/` 和 `adb`
- `cmdline-tools/*/`，以及其中的 `sdkmanager`、`avdmanager`
- `system-images/**`
- `platforms/**`
- `build-tools/**`

`Pkg.Revision` 转成 `Revision`。
有的包不写 `Pkg.Path`。
这时用 `source.properties` 相对 SDK 的目录当作包 ID。
扫到的包进入 `installed_packages`。
`Kit::list_installed` 直接返回这份数据，不再启动子进程。

#### cmdline-tools

多个 `cmdline-tools/*` 时，`sdkmanager` 和 `avdmanager` 各自取修订号最高、且 `bin` 下真有该文件的一份。
`tools/bin` 里的旧程序进入 `legacy_tools`，状态是 `report_only`。
它们不会成为任何能力的实现。
补救是安装 `cmdline-tools` 的当前包。

#### 未完成计划

同时读取库数据目录的 `plans/*.json`。
持有进程不是当前进程，且该进程已不存在时，条目进入 `incomplete_plans`，并带一条 `incomplete_plan` 诊断。
调用方用 `recover_incomplete_plans` 回滚或清掉这些计划。

### Java {#java}

`sdkmanager` 和 `avdmanager` 需要 Java 17 或更高。
Java 探针和 Android CLI 版本探测一起做。
探针命令是 `java -XshowSettings:properties -version`。

#### 已有 `JAVA_HOME`

`JAVA_HOME` 有值时先检查它：

- 路径必须是绝对路径。
- `$JAVA_HOME/bin/java` 必须存在。
- 主版本必须不低于 17。
- 目录无效、版本过低或探针失败时，写针对 `JAVA_HOME` 的 `probe_failed`。

#### 没有 `JAVA_HOME`

没有 `JAVA_HOME` 时，从合并后的 `PATH` 找 `java`：

- 主版本不低于 17 时，用 `java.home` 写入快照。来源是 `platform_default`。父目录是 `/usr` 时不采用。
- 找不到、退出码非 0，或版本低于 17 时，只把 Java 标成不可用。
- 这种失败不往 `snapshot.diagnostics` 里加环境级诊断。

#### 工具状态

Java 不可用时，已找到的 `sdkmanager` 和 `avdmanager` 状态改为 `unavailable`。
原因码是 `tool_not_ready`，补救是安装 Java 的手动步骤。

#### 注入子进程

注入 `JAVA_HOME` 时，按 `caller_override`、`process_environment`、`login_shell`、`platform_default` 取第一个非空值。
若 `JAVA_HOME` 已经触发 `probe_failed`，则不注入。

## 主机

### 平台与 ABI

`Platform` 只区分三档：`mac_os`、`linux`、`unsupported`。
CPU 架构在执行时用 `uname` 读取，不在其他 crate 里按编译目标分支。
Arm64 对应 ABI `arm64-v8a`。
x86_64 对应 ABI `x86_64`。
认不出的架构把 ABI 标成 `unavailable`。

`Host.supported` 目前只在 macOS arm64 和 Linux arm64 上为真。
其他组合仍会完成探测并返回能力矩阵。
除 `environment`、`capabilities`、`refresh` 以外，能力带上 `platform_not_supported`。

### 硬件加速

硬件加速写入 `snapshot.acceleration`：

- macOS 读 `sysctlbyname("kern.hv_support")`，后端是 `hvf`。
- Linux 打开 `/dev/kvm`，后端是 `kvm`。区分设备不存在和当前进程没有读写权限。

它只挡住 `runtime_start` 和 `runtime_start_custom`。
没有 `/dev/kvm` 时，包管理和 AVD 文件操作仍可做。

## 路由 {#routing}

### 能力与预检

能力描述的是主机、工具和 `Policy` 这些静态条件。
某台设备是否已启动、名字是否冲突、镜像是否已安装，留在对应操作的预检里。
预检失败返回 `precondition_failed`，不返回空结果，也不留下一个挂起的 `Operation`。

### 偏好顺序

`ToolPreference.entries` 非空，且该能力有多个候选时，`Router` 把出现在表里的候选按表序提前。
没出现的候选保持原来的相对顺序。
第一个前提都满足的候选成为实现。
都不满足时，能力收集各候选缺的 `Reason` 和 `Remedy`。
表里没有的能力返回 `not_implemented`。

### 默认候选

主机 `supported` 为假时，下表除前三行以外都带 `platform_not_supported`。
`environment`、`capabilities`、`refresh` 仍可用。

| 能力 | 默认顺序 | 前提 |
| --- | --- | --- |
| `environment`、`capabilities`、`refresh` | `platform_probe` | 无 |
| `packages_list_installed` | `installed_sdk_files` | 无 |
| `packages_list_available` | `android_cli`，然后 `sdkmanager` | 对应工具可用 |
| `packages_install`、`packages_remove`、`packages_update` | `android_cli`，然后 `sdkmanager` | 工具可用，且 `explicit_install` |
| `devices_list`、`devices_get` | `avd_files` | 无 |
| `devices_profiles` | `avdmanager`，然后 `android_cli` | 对应工具可用 |
| `devices_plan_create`、`devices_plan_create_custom_hardware` | `avdmanager`，然后 `android_cli` | 见下 |
| `devices_plan_edit`、`devices_plan_move`、`devices_plan_duplicate` | `avd_files` | `adb`，且 `file_operations` |
| `devices_delete` | `avdmanager`，然后 `android_cli` | 见下 |
| `runtime_running`、`runtime_boot_status` | `runtime_discovery` | `adb` |
| `runtime_start`、`runtime_start_custom` | `emulator_binary` | 硬件加速、`emulator`、`adb` |
| `runtime_stop`、`runtime_stop_all` | `adb_emu_kill`，然后 `android_cli` | 对应工具可用 |
| `runtime_logs` | `avd_files` | 无 |
| `snapshots_list` | `avd_files` | 无 |
| `snapshots_save`、`snapshots_load` | `adb_emu_snapshot` | `adb` |
| `snapshots_delete` | `adb_emu_snapshot`，然后 `avd_files` | `adb`。文件实现还要 `file_operations`。 |

#### 创建设备

创建设备的两个实现：

- `avdmanager` 需要 `avdmanager`、`emulator`、`adb` 和 `file_operations`。
- `android_cli` 需要 `android`、`emulator`、`adb`、标准 AVD 目录和 `file_operations`。

标准 AVD 目录指设备位于 Android 用户目录下。
Android CLI 会忽略单独的 `ANDROID_AVD_HOME`。

#### 删除设备

删除设备的两个实现：

- `avdmanager` 需要 `avdmanager` 和 `adb`。
- `android_cli` 需要 `android`、`adb` 和标准 AVD 目录。

#### 未完成计划的恢复

`recover_incomplete_plans` 不在上表里。
它单独要求 `adb` 和 `file_operations`。

## 刷新

### 完整探测

`Kit::new_async` 和 `Kit::refresh` 走完整探测。
登录 shell、Java 探针和 `android --version` 受 `timeouts.command_seconds` 约束，默认 30 秒。
平台描述、SDK 目录扫描和 `source.properties` 读文件走 Tokio blocking pool。

`Kit::new` 在当前线程走同一条探测。
同步构造和异步构造得到的快照语义相同。

### 包变更之后

`install`、`remove`、`update`，以及打开了 `implicit_install` 的创建设备，改完本地包之后只重扫 SDK 目录。
这次刷新复用已有的 Java 结论，并重算能力矩阵。
它不重新启动登录 shell，也不再执行 Java 探针或 `android --version`。
