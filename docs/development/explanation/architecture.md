# 分层架构

本文说明为什么分成这些 crate，以及一次调用经过哪些层。

## 一次调用

调用官方工具之前，库先回答三个问题：

1. 这台主机有哪些工具和路径？
2. 这个操作现在能不能做？
3. `Policy` 是否允许对应的副作用？

然后 `Kit` 按能力选出实现。
驱动构造命令。
`process` 创建子进程。
结果再转成 `model` 里的类型。

```mermaid
flowchart LR
    Caller[调用方] --> Kit[Kit]
    Kit --> Snapshot[环境快照]
    Snapshot --> Matrix[能力矩阵]
    Kit --> Route[Router]
    Route --> Drivers[工具驱动]
    Route --> Files[AVD 文件]
    Drivers --> Process[进程执行]
    Process --> Platform[平台边界]
    Kit --> Model[model]
```

查询机型时，顺序是：

1. `Kit::profiles` 检查 `devices_profiles`。
2. `Router` 选中 `avdmanager`，或备选 `android_cli`。
3. 快照提供工具路径、SDK 路径、Android 用户目录，以及可用的 `JAVA_HOME`。
4. 驱动构造 `avdmanager list device`，或 `android emulator create --list-profiles`。
5. `process` 处理超时、输出和进程组。
6. 驱动检查输出。`core` 转成 `Profile` 列表。

## 各层做什么

### 公共类型

`model` 放 Rust 和 Swift 共用的记录、枚举、错误码、能力和计划。
这些类型可以序列化。
这一层不做 I/O，也不依赖其他 crate。
工具的临时输出不进这一层。
JSON 形状见 [JSON 数据契约](../../reference/json.md)。

### 执行原语

这三层不知道「创建设备」或「启动模拟器」。

#### `platform`

`platform` 是唯一写操作系统差异的 crate。
默认路径、可执行文件名和进程组都在这里。

#### `process`

`process` 创建短生命周期子进程。
它统一处理环境变量、stdin、stdout、stderr、超时和取消。

#### `avdfs`

`avdfs` 读取和改写 AVD 文件。
`IniDocument` 保留未知行、键顺序，以及值里的 `=`。

### 工具与探测

#### `drivers`

`drivers` 按官方工具构造命令、解析输出，并把已知失败映射成稳定错误码。
驱动不选择用哪个工具，也不把多步合成一个操作。
见 [工具驱动](../internals/drivers.md)。

#### `env`

`env` 探测一次主机，得到不可变的 `EnvironmentSnapshot`。
`Router` 再用这份快照得到 `CapabilityMatrix`。
同一次操作不会因为 `PATH` 变了而换工具。
只有 `Kit::refresh` 会重新探测，并换掉整份快照。
能力只描述静态条件，例如平台和工具是否可用。
设备是否已启动、名称是否冲突，由各操作自己的预检处理。
见 [环境与路由](environment.md)。

### 门面与绑定

#### `core`

`core` 提供线程安全的 `Kit`。
查询直接返回数据。
长任务返回 `Operation`。
多步操作先编译成 `Plan`。
Rust 调用方只依赖包 `avdkit`。

#### `ffi`

`ffi` 用 UniFFI 导出 `Kit`、公共记录和 `Operation`。
Swift 侧的手写适配把 `Task` 取消接到 `Operation::cancel`。

## 依赖方向

依赖从 `ffi` 和 `core` 指向下面的 crate。
不能反向引用。

```text
ffi       →  core
core      →  env, drivers, avdfs, process, platform, model
env       →  drivers, process, platform, model
drivers   →  process, model
avdfs     →  platform, model
process   →  platform, model
platform  →  model
model     →  无 workspace 依赖
```

另外四条：

- `model` 不依赖任何 workspace crate。
- 每个内部 crate 只声明自己用到的依赖。
- `cfg(target_os)` 只出现在 `platform`。
- `drivers` 不依赖 `core`。语言绑定复用 `model`，不另定义错误和字段。

能力清单见 [能力、原因与补救](../../reference/capabilities.md)。
