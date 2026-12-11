# 分层架构

本文解释代码为什么这样分层，以及一次调用如何从公开 API 到达 Android 官方工具。

## 心智模型

avdkit 把 Android 官方 CLI 工具封装成一套可查询、可回滚、可信赖的 AVD 生命周期接口。它在调用官方工具之前先回答三个问题：

1. 当前主机有哪些工具和路径？
2. 这个操作现在能否执行，不能时缺什么？
3. 调用方是否允许这个操作产生相应副作用？

真正执行时，领域操作再选择工具、构造命令、验证输出，并把工具特有结果转换为稳定的公共模型。

```mermaid
flowchart LR
    Caller[调用方] --> Kit[Kit 门面]
    Kit --> Snapshot[环境快照]
    Snapshot --> Matrix[能力矩阵]
    Kit --> Route[领域路由]
    Route --> Drivers[工具驱动]
    Route --> Files[AVD 文件原语]
    Drivers --> Process[进程执行]
    Process --> Platform[平台边界]
    Kit --> Model[公共模型与错误]
```

例如，查询机型目录时：

1. `Kit.profiles()` 检查 `devices_profiles` 能力，按路由选中 `avdmanager`（或备选 `android_cli`）。
2. 环境快照给出已验证的工具路径、SDK 路径、Android 用户目录以及可选 `JAVA_HOME`。
3. `drivers` 构造 `avdmanager list device`（或 `android --sdk=<SDK> emulator create --list-profiles`）。
4. `process` 负责超时、输出捕获和进程组清理。
5. 驱动验证输出格式，`core` 将结果转换为统一的 `Profile` 列表。

## 分层

### 公共契约：`model`

`model` 定义所有出口共用的记录、枚举、错误码、能力和计划。这里的类型可以序列化，但不执行 I/O，也不依赖 workspace 中的其他 crate。JSON 形状见 [JSON 数据契约](../../reference/json.md)。

字段进入 `model`，意味着 Rust API 和语言绑定要共享它的语义。工具临时输出不应直接进入这一层。

### 平台与执行原语：`platform`、`process`、`avdfs`

- `platform` 是唯一可以处理目标操作系统差异的 crate。默认路径、可执行文件名和进程组行为都集中在这里。
- `process` 执行短生命周期子进程，统一处理环境变量、stdin、stdout、stderr、超时和取消。
- `avdfs` 读取和改写 AVD 文件。INI 原语保留未知行、键顺序以及值中的 `=`。

这三层不知道“创建设备”或“启动模拟器”等领域意图。

### 官方工具适配：`drivers`

每个官方可执行文件对应一个驱动。驱动负责按工具版本构造命令、清洗并解析输出、声明成功特征，并将已知失败映射为稳定错误码。

驱动不决定一个领域操作应该优先使用哪个工具，也不组合多个步骤。详见[工具驱动](../internals/drivers.md)。

### 环境与能力：`env`

`env` 探测一次主机，生成不可变的 `EnvironmentSnapshot`。`core` 的领域路由再根据快照推导 `CapabilityMatrix`。

快照避免一次操作中途因为环境变量或 PATH 变化而使用不同工具。调用 `Kit.refresh()` 才会重新探测并整体替换快照。

能力只描述静态条件，例如平台和工具是否可用。设备是否正在运行、名称是否冲突等请求相关条件由操作预检处理。探测规则见[环境与路由](environment.md)。

### 领域门面：`core`

`core` 暴露线程安全的 `Kit`：

- 查询直接异步返回数据
- 长任务返回可观察、可取消的 `Operation`
- 组合操作先编译为可序列化的 `Plan`

固定工具选择由可单独测试的领域路由完成；预检、计划补偿和公共模型转换也属于这一层。Rust 调用方只需要依赖包 `avdkit`，不需要直接依赖内部 crate。

### 出口：`ffi`

`ffi` 用 UniFFI 导出 `Kit`、公共记录与枚举、异步方法和 `Operation`，Swift 易用层在其上适配 `AsyncThrowingStream` 与 `Task` 取消。

## 依赖规则

依赖始终从出口和领域层指向基础层，不能反向引用：

```text
ffi       → core
core      → env, drivers, avdfs, process, platform, model
env       → drivers, process, platform, model
drivers   → process, model
avdfs     → platform, model
process   → platform, model
platform  → model
model     → 无 workspace 依赖
```

额外约束：

- `model` 不依赖任何 workspace crate
- 每个内部 crate 只声明实际使用的依赖，避免层次边界随 Cargo 依赖图漂移
- 目标操作系统条件分支只出现在 `platform`
- `drivers` 不依赖 `core`，避免把领域策略写进工具解析
- 所有出口复用 `model`，不各自发明错误和字段

## 功能覆盖

公开出口贯通以下能力闭环：

- 环境探测（含宿主机 HVF / `/dev/kvm` 硬件加速探测、Java 17+ / `JAVA_HOME` 可用性校验）、能力查询（含结构化原因与补救建议）与刷新
- 配置与策略：SDK 根目录覆盖、`Policy`（隐式安装、显式包管理开关、许可自动接受、文件操作开关、`--no-metrics`）、`ToolPreference` 路由偏好、`Timeouts` 五类超时覆盖与 `backup_dir` 事务备份目录
- SDK 包列表（已安装与远程可安装）、安装、移除与更新（支持 `android_cli` 与 `sdkmanager`）
- 机型目录查询（`avdmanager` 完整机型目录与显示名，备选 Android CLI 预设档位）
- AVD 文件设备列表与详情
- 创建（`avdmanager` 直接创建与 Android CLI 备选创建）、编辑、迁移、克隆计划的编译与执行（含自定义步骤与中断恢复）
- AVD 删除（`avdmanager` 与 Android CLI）
- 运行实例、开机状态、启动与停止
- AVD 快照列表、保存、加载、删除与快速启动快照失效清理

未满足前提或受策略限制的路径返回结构化的 `capability_unavailable` 或 `precondition_failed`，而不是空结果或挂起的任务。清单见[能力、原因与补救](../../reference/capabilities.md)。
