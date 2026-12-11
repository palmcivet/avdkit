# 进程执行

本文说明 `crates/process` 怎样创建子进程。
工具输出算成功还是失败，仍由 `drivers` 判断。见 [工具驱动](drivers.md)。

如果每个驱动自己调用 `tokio::process::Command`，超时、进程组和 stdin 会各写一套。
Swift 的 `Task` 取消也接不到 `Operation`。

## 一次调用

### 顺序

短命令的顺序：

1. 已经取消则直接返回 `cancelled`，不启动进程。
2. 子进程进入独立进程组（`process_group(0)`）。
3. 有固定 stdin 就写入管道，否则 stdin 接空设备。
4. 同时等待进程结束、超时或取消。
5. 正常结束时解除进程组保护。失败、超时或取消时，向整组发 `SIGKILL`。

### 命令描述

`CommandSpec` 携带程序路径、参数、本次要覆盖的环境变量、可选工作目录和可选 stdin 字节。
执行器不清空继承来的环境。
`PATH` 等变量仍可使用。
SDK 和 AVD 变量由驱动显式覆盖。
参数不经过 shell。

### stdin

固定 stdin 的写入与 stdout、stderr 的读取并发。
子进程提前退出、还没读完 stdin 时，忽略 `BrokenPipe`。
驱动仍然拿得到真实退出码和错误输出。
`avdmanager` 和 `sdkmanager` 的非交互确认走这条路径。

## 输出

### `Output`

正常结束时，`Output` 有可选的数字退出码、原始 stdout 和原始 stderr。
信号终止时可以没有数字退出码。
字节按 UTF-8 容错转成字符串，局部无效字节不会让整次调用失败。

`process` 不把退出码 0 当成成功，也不把非零退出码映射成业务错误。
Android CLI 在部分失败场景下仍会退出 0。见 [工具驱动](drivers.md)。

### 超时与启动失败

| 方法 | 用途 |
| --- | --- |
| `run`、`run_with_timeout` | 读完整输出。 |
| `run_cancellable`、`run_cancellable_with_timeout` | 同上，并可取消。 |
| `run_streaming`、`run_streaming_with_timeout` | 边读边回调，同时留下完整 `Output`。 |

超时的错误码是 `timeout`。
可执行文件不存在是 `tool_not_found`。
其他启动或等待中的 I/O 错误是 `internal`。
这些错误表示驱动没有一份完整输出可以解释。
工具已经跑完但格式未知，用的是驱动层的 `tool_output_unrecognized`。

### 流式读取

有 `StreamObserver` 时，输出按 LF 和 CR 切段，回调给执行器做成 `Event::Log`。
无论有没有回调，stdout 和 stderr 都并发读取，避免管道写满后子进程堵住。

## 取消与进程组

### 取消

`CancellationToken` 可以克隆。
任一克隆调用 `cancel` 后，状态保持为已取消。
重复取消没有额外动作。
还没启动的调用不会创建进程。
正在等待的调用返回 `cancelled`。

```text
Swift Task 取消
  → Operation.cancel()
  → CancellationToken
  → Runner
  → ProcessGroup
```

UniFFI 的 Swift async 桥接不会传播 `Task.cancel()`。
Swift 手写层用 `withTaskCancellationHandler` 调用 `Operation.cancel()`。
实验结果见 [UniFFI 与 Swift 6](../findings/uniffi-swift.md)。

创建计划已经用这条链路调用 Android CLI。
取消创建会终止工具进程组，并在需要时清掉部分创建的 AVD。

### 终止整组

Android 工具可能再启动 shell、下载进程或 Java 进程。
只杀掉直接子进程时，后代还可能占着 SDK 锁，或写下载缓存。
调用方已经收到取消之后，它们仍可能改磁盘。

启动前把子进程放进新进程组。
结束保护时对负的组 ID 发 `SIGKILL`。
组已经不存在（`ESRCH`）视为完成。

### 平台限制

查询进程对应的可执行文件只在 macOS 和 Linux 上实现。
其他目标返回不支持，并映射成 `platform_not_supported`。
建进程组、查询进程是否存在、向进程组发信号，直接使用 Unix 调用，没有这条回退。
能力矩阵不会在未支持的主机上打开业务操作。见 [路由](../explanation/environment.md#routing)。

## 两类进程

### 短命令

`Runner` 拥有短命令。查询、安装、删除和控制命令应随调用结束而结束，所以 `kill_on_drop` 为真。

### 模拟器

模拟器主进程要在启动它的调用结束之后继续存在。
这种启动使用新会话（`setsid`）。
stdout 和 stderr 写入文件，并且不会在调用结束时杀掉该进程。
之后由发现和停止接手。见 [运行时](../../guide/runtime.md)。
