# Android CLI 环境与调用行为

实测环境：macOS arm64，Android CLI `1.0.15985488` / `1.0.16457483`。

## 分发与调用

### 启动器

- `android` 为 Rust 启动器（`~/.android/bin/android-cli`），内置 JRE 与 `main.jar`（解压于 `~/.android/cli/bundles/<hash>/`），不依赖本机 Java。

### `androidrc`

- `~/.androidrc` 中的参数（例如 `--sdk=<path>`）会自动附加到每次 `android` 调用；`--no-metrics` 关闭数据收集。
- `android info sdk` 输出当前 SDK 路径。

### 并发

- 每次调用都会打开 `~/.android/cli/bundles/lock`，但安装进行中并发调用另一条 `android` 命令不会被阻塞。

## 退出码与输出

- 实测错误场景的退出码均为 `0`。
- 错误信息不固定流向：部分写入 stderr（如 `Device <id> doesn't exist`、`AVD <id> already exists`），部分写入 stdout（如 `Package <pkg> not found.`、`error: key <key> not found.`）。
- 不提供 JSON 输出；stdout 末尾可能附带版本更新提示（`A new version of Android CLI is available...`）。

## 环境变量

### AVD 目录

- 只把 `ANDROID_AVD_HOME` 指向临时目录后执行 `android emulator create medium_phone`，设备仍写入 `ANDROID_USER_HOME/avd`；该命令没有使用单独指定的 AVD 目录。
- 同时把 `ANDROID_USER_HOME` 指向临时目录后，创建结果写入该临时用户目录下的 `avd`。

### 首次运行

- 全新的 `ANDROID_USER_HOME` 会使 Android CLI wrapper 安装内嵌 bundle，并在 `--version` 的版本号之前输出条款和提示文本。
- `ANDROID_USER_HOME/cli/tos_displayed` 记录条款已经显示；在隔离用户目录中链接已有 `cli` 目录后，`--version` 不再输出条款文本。
