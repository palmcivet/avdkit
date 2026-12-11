# 工具驱动

`drivers` 把不稳定的官方工具行为隔离起来，使 `core` 只面对可靠的数据和错误。

## 边界

当前接入五个官方可执行文件：

- `android`：SDK 包管理、六个预设机型以及备选 AVD 操作
- `sdkmanager`：备选 SDK 包列表、安装、卸载与更新
- `avdmanager`：完整机型目录与显示名查询、按目标 ID 与自定义路径直接创建及删除 AVD
- `emulator`：解析 AVD 列表并由运行时执行器直接启动
- `adb`：运行实例、开机状态、停止控制与在线快照操作

每个驱动负责单条命令的构造和解释，不负责判断领域操作应该选哪个工具、组合多个命令和文件步骤、应用调用方策略，或把工具原始结构直接暴露给公共 API。这些决策留在 `core`。因此同一个驱动解析器可以被环境探测、查询和组合计划复用。

## 从领域请求到解析结果

```text
core 选择实现
  → Invocation 构造命令
  → ToolEnvironment 注入路径
  → Runner 执行
  → NormalizedOutput 清洗
  → 命令专用解析器验证成功或分类错误
  → core 映射为 model 类型
```

解析器返回工具层数据。`core` 再补上公共模型的字段语义，例如把机型 ID 变成 `Profile`。

## 命令构造

`Invocation` 保存工具种类、已探测到的可执行文件、独立参数、本次调用的环境变量以及可选的固定 stdin 字节。

Android CLI 调用始终显式加入 `--sdk=<snapshot.paths.sdk_root>`，`sdkmanager` 调用始终显式加入 `--sdk_root=<snapshot.paths.sdk_root>`。这使环境快照成为唯一 SDK 来源，避免用户 `~/.androidrc` 或脚本所在位置把命令重定向到另一个 SDK。只有策略值为 `no_metrics` 时才向 Android CLI 加入 `--no-metrics`。

`ToolEnvironment` 从 `EnvironmentSnapshot` 构造，覆盖子进程中的 `ANDROID_HOME`、`ANDROID_SDK_ROOT`（两者都指向选中的 SDK）、`ANDROID_USER_HOME`、`ANDROID_AVD_HOME`，并注入探测通过的非空 `JAVA_HOME`（若环境探测阶段 `JAVA_HOME` 触发了 `probe_failed` 诊断则不予注入）。它不修改当前进程或用户配置。查询调用使用 `execute`；属于长任务的调用使用 `execute_cancellable` 或流式接口。

## 为什么不能相信退出码

Android CLI 1.0.x 与 `sdkmanager` 20.0 均已实测在部分错误场景（如 AVD 不存在、名称冲突、卸载不存在的包、未接受许可而跳过安装）下返回退出码 0。错误有时写入 stdout，有时写入 stderr。因此统一规则是：

1. 先在两个输出流中匹配已知错误特征
2. 再验证这条命令自己的成功格式
3. 两者都不匹配时返回 `tool_output_unrecognized`

不能编写“退出码为 0 就返回空列表”的解析器。空列表必须是该命令明确定义且能够识别的成功输出。

已知错误映射到稳定错误码，例如 `Package … not found.` → `package_not_found`，`AVD … already exists` → `name_conflict`，`Device … doesn't exist` → `precondition_failed`。原始文本保留在 `Diagnostic`，但不会成为调用方必须解析的契约。

## 输出规范化

工具原始输出先转换为 `NormalizedOutput`。规范化只处理所有工具真正共有的格式清洗：删除 ANSI 颜色序列、同时按 CR 和 LF 拆分、去除每行两端空白并跳过空行，仍然区分 stdout 与 stderr。

注意：`NormalizedOutput` **不能**在全局删除 `Warning:` 开头的行，因为 `sdkmanager` 的包不存在错误以 `Warning: Failed to find package ...` 与 `Warning: Unable to find package ...` 输出。Android CLI 的 `Warning:` 与版本更新提示、`cmdline-tools` 的仓库加载进度前缀等工具特有噪声，均留在各自驱动的解析器内按需过滤。解析失败时，诊断使用未清洗的原始输出，便于新增 fixture 和定位工具版本变化。

## 当前解析覆盖

### Android CLI

已实现版本号、`info sdk` 路径、`emulator create --list-profiles` 的六个预设机型、`sdk list --all` 的远程可安装包列表，以及首次运行未完成、AVD 不存在、名称冲突、SDK 包不存在、缺少远端仓库索引、更新触发降级和归档校验失败的错误识别。这些解析与错误分类均已接入环境探测、`Kit` 查询和长任务执行器。实测行为见 [Android CLI SDK 包管理行为](../findings/android-cli-sdk.md)、[Android CLI 模拟器与 AVD 行为](../findings/android-cli-emulator.md) 与 [Android CLI 环境与调用行为](../findings/android-cli-environment.md)。

### sdkmanager

已实现 `--list` 的可安装包解析（兼容经典管道对齐表格与新版空白分隔输出，跳过 `Loading local repository` 等进度帧及末尾 `Available Updates:` 区块）、流式进度条比例解析（将清单拉取与更新计算阶段映射为不定进度 `None`，将下载与解压阶段映射为 `0.0..=1.0` 比例），以及包不存在（含 `--uninstall` 退出码为 0 的 `Warning: Unable to find package`）、许可未接受跳过安装（退出码为 0）、远端索引不可用、Java 环境未就绪和校验和失败的错误分类。实测行为见 [cmdline-tools 实测行为](../findings/cmdline-tools.md)。

### avdmanager

已实现 `list device` 的完整机型定义解析（提取引号内的机型 ID、`Name:` 显示名称、`OEM :` 厂商与可选 `Tag :` 标签，支持含空格或括号的机型 ID 并推导 `FormFactor`），以及 `create avd` / `delete avd` 的成功校验和名称冲突、AVD 不存在、系统镜像无效、机型不存在、缺少 `emulator` 包、`hardware-properties.ini` 不可读与 Java 环境未就绪的错误分类。实测行为见 [cmdline-tools 实测行为](../findings/cmdline-tools.md)。

### emulator

已实现 `emulator -list-avds` 的名称解析与启动失败输出特征分类（识别非法参数、实例锁冲突、磁盘空间不足、系统镜像路径损坏、HVF / KVM 虚拟化加速失败及 GPU / EGL / Vulkan / gfxstream 初始化失败，同时要求子系统名称伴随明确失败谓词以排除正常启动日志）。`-list-avds` 解析器允许空列表，并过滤可能混入 stdout 的 `INFO`、`WARNING` 和 `ERROR` 日志行。设备列表与详情由 `avdfs` 读取，见[设备与机型](../../guide/devices.md)。

### adb

已实现 `adb devices -l`、运行时探针以及模拟器控制台快照命令：保留 serial 与原始状态，将 `product:`、`model:`、`transport_id:` 等列保存为键值字段，解析 `getprop` 或 emulator console 返回的 AVD ID，判断 `sys.boot_completed` 与 `pm path android`，验证 `adb emu kill` 的确认输出，并解析 `adb -s <serial> emu avd snapshot save|load|del <id>` 的 `OK` / `KO:` 输出（将 `internal error`、`i/o error` 映射为 `internal`，其余 `KO:` 与命令执行中途设备断连映射为 `precondition_failed`）。

驱动不会丢弃离线设备。哪些状态应进入公共运行实例，由 `core` 决定。

## 为什么不解析 Android CLI 的对齐表格

`android emulator list --long` 使用空格对齐列。CJK 显示名称的终端宽度与字符数不同，会让后续列错位。项目因此采用更稳定的数据源：设备列表和详情读取 AVD 目录，serial 与运行状态组合 adb 和运行发现文件。Android CLI 表格只作为必要时的备选，不作为主数据源。

## Fixture 是驱动契约

解析测试不在 CI 中安装 Android SDK，而是回放真实输出：

```text
fixtures/<平台>/<工具>/<版本>/<场景>.json
```

一个 fixture 同时记录命令、退出状态、stdout、stderr、采集日期和脱敏项。写入仓库前必须用 `<SDK>`、`<HOME>` 等占位符替换机器路径，用测试前缀替换 AVD ID，记录每项脱敏，保留 CR、LF 和输出流归属，并且不“修正”工具原本不合理的退出码。

当前 fixture 覆盖 macOS arm64 上的 Android CLI 1.0.15985488、emulator 37.1.11、adb 37.0.1，以及 Linux arm64 容器环境下的 `sdkmanager` 20.0 与 `avdmanager` 23.0。

## 为驱动增加一条命令

1. 在测试前缀和只读优先的约束下录制真实成功与失败输出
2. 构造独立参数和完整 `ToolEnvironment`
3. 只做必要的公共规范化
4. 先识别已知错误，再验证成功格式
5. 未知格式返回 `tool_output_unrecognized` 和完整诊断
6. 用 fixture 覆盖解析和错误分类
7. 最后在 `core` 中映射为公共模型并开放能力
