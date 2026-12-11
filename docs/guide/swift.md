# Swift 绑定

Swift 绑定和 Rust 共用 `model` 里的语义。Swift 侧只适配语言运行时，不重新解释 Android 工具的输出。

## 引入

Swift 包支持 macOS 13 及以上的 Apple Silicon。用 Swift Package Manager 引入版本标签。标签不带 `v` 前缀。包标识是仓库名的小写形式 `avdkit`，产品名是 `Avdkit`。

```swift
dependencies: [
    .package(url: "https://github.com/palmcivet/avdkit.git", from: "0.1.0"),
],
targets: [
    .target(name: "App", dependencies: [
        .product(name: "Avdkit", package: "avdkit"),
    ]),
]
```

```swift
import Avdkit

let kit = try Kit(config: defaultKitConfig())
let report = try await kit.environment()
```

## 绑定里有什么

UniFFI 导出这些内容：

- `Kit`：同步构造、异步查询、计划的编译和执行、启动和停止、快照，以及包操作。
- `KitConfig`：`sdkRoot`、`policy`、`toolPreference`、五类超时、`backupDir`，以及 `defaultKitConfig()`。
- 环境、能力、补救、设备、机型、硬件、启动选项、日志、快照、包、计划和事件。
- `appendCustomStep(plan:id:description:)`，以及回调协议 `CustomStepHandler`。回调返回的 `BindingError` 保留原来的稳定错误码。
- 与稳定错误码对应的 `BindingError`。
- `Operation.nextEvent()`、`cancel()` 和 `result()`。

标识符在 Swift 边界是字符串。进入 Rust 之前仍走原来的构造检查。计划记录同时留下给 Swift 展示的步骤，和完整的序列化 JSON。执行时回到同一条 Rust `Plan` 检查路径。

## 新增的枚举值

Rust 里会继续增加变体的枚举标了 `non_exhaustive`。Swift 枚举一旦生成就是封闭的。核心在次版本里新增的值按下面的规则进入 Swift：

- 能归类的，映射到已有分支。错误码归为 `internal`，平台归为 `unsupported`，CPU 架构和包类型归为 `other`。
- 其余枚举有显式的 `unknown`：`AccelerationBackend`、`CapabilityId`、`ReasonCode`、`RemedyKind`、`BootStatus`、`CorruptedDeviceCode`、`FormFactor`、`PlanKind`、`PlanStepKind`。
- `Event` 和 `OperationResult` 的 `unknown` 带上该值的完整 JSON。

当前核心的每个值都有对应的 Swift 分支。`unknown` 只用来承接更新版本的核心新增的值。

## 取消

Swift 包在生成绑定上加了两个接口：

- `Operation.events`：`AsyncThrowingStream<Event, Error>`。
- `Operation.value()`：等待最终结果。

`events` 结束时会调用 `cancel()`。调用方丢掉这个流时，也会调用 `cancel()`。这次调用是幂等的。`value()` 在 Swift 任务取消时调用 `cancel()`，并在 Rust 返回后再调用 `Task.checkCancellation()`。所以调用方看到的是标准 `CancellationError`。

UniFFI 生成的 async 桥接不会自动传播 `Task.cancel()`。必须由这两个手写接口把取消接到 `Operation.cancel()`。实验记录见 [UniFFI 与 Swift 6](../development/findings/uniffi-swift.md)。
