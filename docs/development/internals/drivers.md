# 工具驱动

本文说明驱动怎样把官方工具的输出收成稳定数据。
工具原始输出见 [实测](../findings/cmdline-tools.md)。

## 边界

| 工具 | 这个驱动做的事 |
| --- | --- |
| `android` | 版本、`info sdk`、六个预设机型、`sdk list`。 |
| `sdkmanager` | `--list`、进度比例、安装和删除的已知失败。 |
| `avdmanager` | `list device`、`create avd`、`delete avd`。 |
| `emulator` | `-list-avds`，以及启动失败的输出分类。 |
| `adb` | `devices -l`、开机探针、`emu kill`、快照命令。 |

一次调用带上工具、可执行文件、参数、本次环境变量和可选 stdin。
子进程环境从快照取出 SDK、用户目录、AVD 目录和可用的 `JAVA_HOME`。
短查询读完再返回。长任务可以取消。

驱动不决定用哪个工具，也不读 `Policy`。
探测、查询和计划可以复用同一套解析。
公共模型的字段语义由 `core` 补上。例如机型 ID 变成 `Profile`。

## 构造命令

### SDK 参数

后续的 `android` 命令始终加上 `--sdk=<paths.sdk_root>`。
`sdkmanager` 始终加上 `--sdk_root=<paths.sdk_root>`。
这样快照是后续命令的唯一 SDK 来源。
`~/.androidrc` 或脚本位置不能把命令指到另一份 SDK。

`android --version` 和 `android info sdk` 不传 `--sdk`。
这两条要问的是工具自己看到的 SDK。
只有 `AndroidCliMetrics::NoMetrics` 才加 `--no-metrics`。

### 子进程环境

这次调用覆盖子进程里的 `ANDROID_HOME`、`ANDROID_SDK_ROOT`、`ANDROID_USER_HOME`、`ANDROID_AVD_HOME`。
`JAVA_HOME` 的注入规则见 [Java](../explanation/environment.md#java)。
它不改当前进程，也不改用户的配置文件。

## 解析输出

### 退出码

Android CLI 1.0.x 和 `sdkmanager` 20.0 都出现过失败仍退出 0。
例子包括 AVD 不存在、名称冲突、删除不存在的包、许可未接受就跳过安装。
错误有时在 stdout，有时在 stderr。
原始句子见实测记录。

解析固定三步：

1. 在 stdout 和 stderr 里匹配已知错误。
2. 再检查这条命令自己的成功格式。
3. 都不匹配则返回 `tool_output_unrecognized`。

空列表必须是该命令写明的成功输出。
不能因为退出码是 0 就返回空列表。
`emulator -list-avds` 允许空列表，并丢掉混进 stdout 的 `INFO`、`WARNING`、`ERROR` 行。

有的命令在没有已知错误、且退出码为 0 时视为成功。
列表解析不走这条路。

### 已知错误

已知错误进稳定错误码。原文留在 `Diagnostic`，不作为调用方要自己解析的契约。

| 工具 | 特征 | 错误码 |
| --- | --- | --- |
| `android` | 服务条款或首次执行 | `precondition_failed` |
| `android` | `doesn't exist` | `precondition_failed` |
| `android` | `already exists` | `name_conflict` |
| `android` | `Package … not found.` | `package_not_found` |
| `android` | 远端索引不可用，或更新需要 `--force` | `precondition_failed` |
| `android` | 归档检查失败 | `internal` |
| `sdkmanager` | `Failed to find package` 或 `Unable to find package` | `package_not_found` |
| `sdkmanager` | 许可未接受 | `precondition_failed` |
| `sdkmanager` | Java 未就绪 | `precondition_failed`，原因 `tool_not_ready` |
| `avdmanager` | 同名 AVD | `name_conflict` |
| `avdmanager` | 镜像无效 | `package_not_found` |
| `avdmanager` | 机型不存在、缺 `emulator`、`hardware-properties.ini` 不可读 | `precondition_failed` |
| `adb` | `KO:` 且含 `internal error` 或 `i/o error` | `internal` |
| `adb` | 其他 `KO:`，或命令中途设备断开 | `precondition_failed` |

### 模拟器与 adb

模拟器启动失败先按输出分类，再由启动流程决定错误码。
子系统名字必须和明确的失败词一起出现，避免把正常启动日志当成失败。

`adb devices` 保留 serial、原始状态，以及 `product`、`model`、`transport_id` 这些列。
它不丢掉离线设备。
哪些状态进入 `RunningInstance`，由启动和停止流程决定。

### 对齐表格

`android emulator list --long` 用空格对齐列。
CJK 显示名的终端宽度和字符数不同，后面的列会错位。
设备列表和详情改读 AVD 目录。
serial 和进程状态组合 adb 与发现文件。
Android CLI 表格只在没有更稳的来源时作备选。

## 清洗

### 公共规则

公共清洗只做这些事：

- 去掉 ANSI 颜色
- 按 CR 和 LF 拆行
- 去掉每行两端空白，跳过空行
- stdout 和 stderr 仍然分开

不要在这一层删除以 `Warning:` 开头的行。
`sdkmanager` 的包不存在错误就是 `Warning: Failed to find package` 和 `Warning: Unable to find package`。
Android CLI 的 `Warning:`、版本更新提示，以及 cmdline-tools 的仓库加载前缀，留在各自解析器里滤掉。
解析失败时，诊断使用未清洗的原始输出，方便补 fixture。

### 进度

`sdkmanager` 把清单拉取和更新计算看成不定进度。
下载和解压看成 `0.0` 到 `1.0`。

## 夹具与新增命令

### Fixture

解析测试不在 CI 里安装 Android SDK，而是回放真实输出：

```text
fixtures/<平台>/<工具>/<版本>/<场景>.json
```

一个 fixture 记下命令、退出状态、stdout、stderr、采集日期和脱敏项。
写入仓库前：

1. 用 `<SDK>`、`<HOME>` 替换机器路径。
2. 用测试前缀替换 AVD ID，并记下每一项脱敏。
3. 保留 CR、LF，以及输出属于 stdout 还是 stderr。
4. 不改正工具本身不合理的退出码。

### 当前覆盖

当前 fixture 覆盖 macOS arm64 上的 Android CLI 1.0.15985488、emulator 37.1.11、adb 37.0.1。
也覆盖 Linux arm64 容器里的 `sdkmanager` 20.0 和 `avdmanager` 23.0。

### 加一条命令

1. 在测试前缀下录制成功输出和失败输出。优先只读命令。
2. 参数分开传递，并带上快照里的 SDK 和 AVD 环境变量。
3. 只做上面的公共清洗。
4. 先识别已知错误，再检查成功格式。
5. 未知格式返回 `tool_output_unrecognized` 和完整诊断。
6. 用 fixture 覆盖解析和错误分类。
7. 最后映射成公共模型，并打开对应能力。
