# 错误

调用方匹配 `code` 和 `reasons`。不要解析官方工具的原文来做分支。原文只放在 `diagnostic` 里。

`Error` 的可选字段写成 `null`，不省略键。进程因信号结束时，`exit_status` 为 `null`。

Rust 里 `diagnostic` 是装箱的。`Error` 可以按值返回。它保持在 128 字节以内。JSON 里它仍是普通对象或 `null`。

`ErrorCode` 会增加变体，用次版本号。Rust 匹配时要有通配分支。Swift 把未知错误码映射为 `internal`，见 [Swift 绑定](../guide/swift.md)。

`reasons` 使用原因码。见 [能力、原因与补救](capabilities.md)。

## 错误码

| 码 | 含义 |
| --- | --- |
| `capability_unavailable` | 平台、工具、策略或实现当前不可用 |
| `invalid_input` | 参数或公共类型不合法 |
| `device_not_found` | 请求的 AVD 不存在 |
| `package_not_found` | 请求的 SDK 包不存在 |
| `precondition_failed` | 这次请求的前提不成立 |
| `name_conflict` | 已有同名项 |
| `device_running` | 目标 AVD 必须先停止 |
| `tool_not_found` | 找不到所需的可执行文件 |
| `tool_output_unrecognized` | 工具已产出输出，但格式不在已知范围内 |
| `launch_failed` | 模拟器在启动过程中失败 |
| `timeout` | 操作没有在时限内结束 |
| `cancelled` | 调用方取消了操作 |
| `platform_not_supported` | 当前主机没有实现 |
| `internal` | 库内部或底层 I/O 失败 |

`CompensationResult` 的字段是 `step`、`succeeded`、`message`。`Diagnostic` 的字段是 `command`、`stdout`、`stderr`、`exit_status`。
