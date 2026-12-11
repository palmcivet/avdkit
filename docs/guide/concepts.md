# 核心概念

本文说明调用前要看的三件事，以及三种返回方式。

## 调用前的三步

有副作用的调用按这个顺序判断：

1. `KitConfig` 合法。
2. 静态能力可用，且 `Policy` 允许。
3. 这次请求的预检通过。

三步都过了才执行。

### 能力

能力来自环境快照和 `ToolPreference`。它描述静态前提：平台、硬件加速、工具、Java，以及策略是否放开这一类操作。

例如 `devices_profiles` 要求 macOS arm64 或 Linux arm64。默认先用 `avdmanager`，不行再用 `android_cli`。工具缺失或未就绪时，原因是 `tool_not_found` 或 `tool_not_ready`。启动模拟器时没有 HVF 或 KVM，原因是 `acceleration_unavailable`。原因上可以带 `Remedy`。

### 策略

策略来自 `KitConfig.policy`。它决定库能不能替调用方安装包、接受许可、改写 AVD 文件，以及是否给 `android` 加上 `--no-metrics`。

策略允许，不等于能力可用。把 `explicit_install` 打开，不会因此装上缺失的工具。把 `explicit_install` 或 `file_operations` 关掉，对应能力变为 `unavailable`，方法入口也会拒绝。

各项开关见 [策略与配置](policy.md)。

### 预检

预检看这次请求和当时的状态。例如名称冲突、设备已启动、创建所需的镜像还没安装。

失败时用 `precondition_failed`、`name_conflict`、`package_not_found` 等错误码。适用时带上 `Reason.remedies`。预检不改能力矩阵。

## `Kit`

Rust 调用方只依赖包 `avdkit`。`Kit` 持有配置和当前环境快照，并提供全部操作。

```rust
let kit = Kit::new_async(KitConfig::default()).await?;
let environment = kit.environment().await?;
let capabilities = kit.capabilities().await?;
```

创建 `Kit` 时先检查整份 `KitConfig`。然后探测主机、路径、工具和已安装的包，得到一份快照，再算出能力矩阵。

`Kit` 是 `Send + Sync`，可以放进 `Arc` 给多个任务共用。查询返回的是快照副本。之后刷新不会改你已经拿到的值。

异步应用用 `new_async()`。没有异步运行时的调用方用 `Kit::new()`。它在当前线程完成探测。

## 环境报告

`environment()` 返回 `EnvironmentReport`。

- `snapshot.host`：平台、CPU 架构，以及当前是否受支持。
- `snapshot.host.android_abi`：探测到的 Android ABI。
- `snapshot.acceleration`：加速后端（`hvf` 或 `kvm`）、是否可用、不可用时的原因和补救。
- `snapshot.paths` 和 `sdk_root_source`：SDK、Android 用户目录、AVD 目录、发现目录、库数据目录，以及 SDK 的来源。
- `snapshot.environment`：参与选择的环境值及其来源。
- `snapshot.tools`：每个官方工具的路径、版本、状态和来源。
- `snapshot.installed_packages`：从 `source.properties` 扫到的包和系统镜像。
- `snapshot.diagnostics`：不阻止探测完成的来源冲突和探针失败。
- `capabilities`：由这份快照算出的能力矩阵。

环境变量、`PATH` 或 SDK 内容变了之后，调用 `kit.refresh().await?`。`refresh()` 整份重建快照和能力矩阵。同一次操作始终用同一份快照。选择规则见 [环境与路由](../development/explanation/environment.md)。

## 先查能力

`capabilities()` 返回全部已声明的能力，不只是当前可用的。

- `available`：带实现名，例如 `android_cli`。
- `unavailable`：带一个或多个原因，以及可选的补救。

```rust
match profile_capability.state {
    CapabilityState::Available { implementation } => {
        println!("profiles use {implementation}");
    }
    CapabilityState::Unavailable { reasons } => {
        for reason in reasons {
            println!("{}: {}", reason.code.as_str(), reason.message);
        }
    }
}
```

就算没有先查询，具体方法仍会再查一次能力。能力查询适合界面和调度。它不能代替方法入口上的检查。矩阵没覆盖的情况见 [能力、原因与补救](../reference/capabilities.md)。

## 三种返回

### 直接返回数据

短查询是异步方法，返回 `Result<T, Error>`。环境、能力、SDK 包、设备、机型、快照列表、已启动实例和开机状态都是这种。

### 返回 `Operation`

安装、删除、启动、停止，以及快照的保存、加载和删除，可能要几秒到几分钟。方法立刻返回 `Operation`。你可以读事件、取消，并等待唯一的最终结果。

```rust
let mut operation = kit.delete_device(id);
while let Some(event) = operation.next_event().await {
    println!("{event:?}");
}
let result = operation.result().await?;
```

`cancel()` 可以重复调用，效果不变。丢掉 `Operation` 不会取消后台任务。要停就调用 `cancel()`。返回 `Operation` 的方法必须在当前 Tokio 运行时里调用。否则操作立刻以 `internal` 结束。启动前就失败的操作不产生事件。事件流直接结束，最终结果就是这个错误。`next_event()` 和 `result()` 接受共享引用。最终结果仍然只能取一次。

### 先编译 `Plan`

创建设备要调用官方工具，再写入镜像、显示名和硬件参数。这类意图先编译成可序列化的 `Plan`。

```rust
let plan = kit.plan_create(draft)?;
```

产生副作用之前，可以显示、记下或审批这份计划。然后用 `execute_plan` 执行。有自定义步骤时用 `execute_plan_with_custom_steps`。`plan_*` 只做编译，不看平台和工具。`execute_plan` 才检查对应能力。见 [组合计划](plans.md)。

## 可选字段

工具能提供的信息不一样。公共模型用 `Field<T>` 表示三种情况：

- `present`：有可靠的值。
- `unavailable`：当前实现或工具没有给出。
- `inapplicable`：这个字段对当前对象没有意义。

`avdmanager list device` 能给出显示名时，`display_name` 为 `present`。退回 Android CLI 的预设机型时，命令只返回 ID，`display_name` 为 `unavailable`。

```json
{ "id": "medium_phone", "display_name": { "state": "unavailable" } }
```

不要把 `null`、空字符串或默认值当成这三种状态。字段形状见 [JSON 数据契约](../reference/json.md)。错误码见 [错误](../reference/errors.md)。
