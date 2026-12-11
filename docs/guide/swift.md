# Swift 绑定

Rust 门面和 Swift 绑定共享 `model` 中的稳定语义。Swift 出口只负责语言运行时适配，不重新解释 Android 工具输出。

## 引入依赖

Swift 包支持 macOS 13 及以上的 Apple Silicon。通过 Swift Package Manager 引入仓库版本标签，标签不带 `v` 前缀。包标识是仓库名的小写形式 `avdkit`，包名是 `Avdkit`：

```swift
dependencies: [
    .package(url: "https://github.com/palmcivet/avdkit.git", from: "0.1.0"),
],
targets: [
    .target(
        name: "App",
        dependencies: [
            .product(name: "Avdkit", package: "avdkit"),
        ]
    ),
]
```

```swift
import Avdkit

let kit = try Kit(config: defaultKitConfig())
let report = try await kit.environment()
```

## UniFFI 边界

`avdkit-ffi` 生成静态库、动态库和 Rust `rlib`。UniFFI 导出：

- `Kit` 及同步构造、异步查询（含 `listCorruptedDevices`、`emulatorLogs`）、计划编译与执行（`planCreate`、`planEdit`、`planMove`、`planDuplicate`、`executePlan`、`executePlanWithCustomSteps`、`recoverIncompletePlans`）、运行时控制（`start`、`stop`、`stopAll`）、快照管理（`listSnapshots`、`saveSnapshot`、`loadSnapshot`、`deleteSnapshot`）和领域方法
- 配置与策略（`KitConfig` 含 `sdkRoot`、`policy`、`toolPreference`、`commandTimeoutSeconds`、`bootTimeoutSeconds`、`stopTimeoutSeconds`、`snapshotTimeoutSeconds`、`packageTimeoutSeconds`、`backupDir` 与 `defaultKitConfig()`）
- 环境（含 `AccelerationStatus`、`AccelerationBackend` 与 `IncompletePlan`）、能力与补救（`Reason`、`Remedy`、`RemedyKind`）、设备与机型（`Device`、`Profile`、`FormFactor`、`CorruptedDevice`、`CorruptedDeviceCode`）、硬件配置（`defaultHardwareConfig()`、`ScreenOrientation`、`GpuMode`、`DefaultBootMode`）、启动选项与日志（`StartOptions`、`defaultStartOptions()`、`EmulatorLogs`）、快照记录（`Snapshot`、`U64Field`）、包、计划、事件和结果记录与枚举（含 `snapshotSaved`、`snapshotLoaded`、`snapshotDeleted`）
- 自定义计划步骤扩展函数 `appendCustomStep(plan:id:description:)` 与回调协议 `CustomStepHandler`（返回的 `BindingError` 保留原始稳定错误码）
- 稳定错误码对应的 `BindingError` 变体
- `Operation.nextEvent()`、`cancel()` 和 `result()`

标识符在 Swift 边界使用字符串，进入 `core` 前仍经过 Rust 构造器校验。计划记录同时保留供 Swift 展示的步骤和完整序列化 JSON，执行时回到同一 Rust `Plan` 校验路径。

Rust 核心中可扩展的枚举标注了 `#[non_exhaustive]`，而 Swift 枚举一旦生成就是封闭的。核心在次版本中新增的值按以下规则进入 Swift：

- 有合理归类的，映射到已有分支：错误码归为 `internal`，平台归为 `unsupported`，CPU 架构和包类型归为 `other`
- 其余枚举带有显式的 `unknown` 分支：`AccelerationBackend`、`CapabilityId`、`ReasonCode`、`RemedyKind`、`BootStatus`、`CorruptedDeviceCode`、`FormFactor`、`PlanKind` 和 `PlanStepKind`
- `Event` 与 `OperationResult` 的 `unknown` 分支携带该值的完整 JSON

当前核心的每个值都有对应的 Swift 分支，`unknown` 只用于承接更新版本核心新增的值。

## 并发易用层

Swift 包在生成绑定上增加两个接口：

- `Operation.events`：`AsyncThrowingStream<Event, Error>`
- `Operation.value()`：等待最终结果

两者在 Swift 任务或流终止时调用幂等的 `Operation.cancel()`。`value()` 使用 `withTaskCancellationHandler`，并在 Rust future 返回后调用 `Task.checkCancellation()`，因此调用方看到标准 `CancellationError`。

UniFFI 生成的 Swift async 桥接不会自动传播 `Task.cancel()`。必须由手写易用层把 Swift 取消接到 `Operation.cancel()`。实测记录见 [UniFFI 与 Swift 6](../development/findings/uniffi-swift.md)。
