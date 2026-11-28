- [工具实测：macOS arm64](#工具实测macos-arm64)
  - [1. 环境](#1-环境)
  - [2. 工具行为](#2-工具行为)
  - [3. 官方文档与社区资料](#3-官方文档与社区资料)
  - [4. 2026-09-29 实验记录](#4-2026-09-29-实验记录)
    - [4.1 操作](#41-操作)
    - [4.2 清理](#42-清理)
  - [5. 未解决](#5-未解决)

# 工具实测：macOS arm64

记录 macOS arm64 上各工具的实际行为。早期实验的完整原始输出只保存在临时目录；目前已把首批只读命令和已确认错误脱敏后保存到 `fixtures/macos-arm64/`，供解析测试回放。

## 1. 环境

- macOS（Apple Silicon）
- Android CLI 1.0.15985488（launcher 1.0.16261425，Homebrew cask `android-cli`）
- emulator 37.1.11，platform-tools 37.0.1，未安装 `cmdline-tools`
- 基线：1 台用户自己的 AVD；镜像只有 `system-images/android-36/google_apis_playstore/arm64-v8a`；没有运行中的模拟器

## 2. 工具行为

| 问题 | 结果 |
| --- | --- |
| `android` 的构成 | Rust 启动器 `~/.android/bin/android-cli`，自带 JRE 与 `main.jar`（`~/.android/cli/bundles/<hash>/`），不需要本机 Java |
| 出错时的退出码 | **始终为 0**。错误信息有时在 stderr（`Device x doesn't exist`、`AVD x already exists`），有时在 stdout（`Package x not found.`、`error: key x not found.`）。只能按文本判断成败 |
| 输出格式 | 没有 JSON 输出；stdout 末尾可能附带 “A new version of Android CLI is available” |
| `emulator` 子命令 | 只有 `create <profile>`、`start [--cold]`、`stop`、`list [--long]`、`remove [--force]`；没有重命名，创建不能指定名字、镜像、硬件 |
| 档位 | `create --list-profiles` 只有 6 个：`small_phone`、`medium_phone`、`medium_tablet`、`small_desktop`、`medium_desktop`、`large_desktop` |
| `emulator create <profile>` 的命名 | AVD ID 就是档位名（`medium_phone`），显示名为 `Medium Phone`，`config.ini` 里的 `AvdId=Medium_Phone` 与文件名不一致 |
| 同一档位建第二台 | 失败：`AVD medium_phone already exists`。同一档位同时只能存在一台 |
| 选哪个镜像 | 本机已有镜像时直接使用，耗时约 0.5 秒，不下载 |
| SDK 为空时 | 自动下载 platform-tools、emulator 等依赖，并**自动写入 `licenses/android-sdk-license`**，没有任何提示 |
| 按文件改 AVD ID | 可行：重命名 `<id>.ini` 与 `<id>.avd/`，改写 `.ini` 的 `path`、`path.rel` 与 `config.ini` 的 `AvdId`。`emulator -list-avds`、`android emulator list` 都能识别，可以正常启动 |
| 改写镜像 | 可行（首次启动前）：从 android-36 Google Play 改为 android-35 Google APIs，需改 `image.sysdir.1`、`tag.id`、`tag.ids`、`tag.display`、`tag.displaynames`、`PlayStore.enabled`、`target`（`config.ini` 与 `<id>.ini` 各一处）。启动后 `ro.build.version.sdk=35` |
| 自定义屏幕与硬件 | 可行：`hw.lcd.width/height/density`、`hw.ramSize`、`hw.cpu.ncore`、`hw.initialOrientation` 全部生效；`hw.device.hash2` 不变也不影响启动 |
| 模拟器是否改写 `config.ini` | 不会。启动后只新增运行时文件（`hardware-qemu.ini`、`emulator-user.ini`、磁盘镜像等） |
| 中文显示名 | `android emulator list --long` 能显示，但表格按字符数补齐，CJK 名称会导致后续列错位，不能按列宽解析 |
| `android emulator start` | 阻塞到开机完成，只有 `--cold` 一个选项 |
| `android emulator list --long` 的运行状态 | 运行中显示 `Online` 和 serial |
| `android emulator stop <id>` | 阻塞到模拟器完全退出（约 3 秒），期间在 stdout 用 `\r` 刷新倒计时 |
| `adb emu kill` | 立即返回 `OK: killing emulator, bye bye`，约 2 秒后进程退出 |
| `android sdk list` | `--all` 约 3 秒（`sdkmanager --list` 需 1–2 分钟）；支持 `*` 通配；包路径用 `/` 分隔；版本如 `7.0.0`，可能带 `(+1)` 后缀；API 有 `36.1`、`37.0`、`-ext18`、`CANARY` 等变体 |
| `android sdk install` 的进度 | 非 TTY 时 stdout 只输出一行 `\r<下载 URL>...`，没有百分比。下载写入 `<sdk>/.sdk/arch/<sha1>.part`，可以通过轮询文件大小估算进度。android-35 google_apis 镜像下载并安装耗时 3 分 37 秒，占用 3.8 GB |
| `android sdk install` 的副作用 | 会改写已安装组件的 `package.xml`（emulator、platform-tools、platforms/android-36）；在 `<sdk>/.sdk/` 下记录安装状态（`refs/head`）与仓库清单缓存（二进制格式） |
| `android sdk remove` | 约 2.5 秒；**会留下空的父目录**（`system-images/android-35/google_apis/`） |
| `source.properties` | emulator 包含 `Pkg.Path`，当前 platform-tools 与系统镜像文件不包含；三者都包含 `Pkg.Revision`，包 ID 需要能从 SDK 相对目录推导 |
| 并发调用 `android` | 每次调用都会打开 `~/.android/cli/bundles/lock`，但安装进行中再调用另一条命令不会被阻塞 |
| 首次运行 | 要解压 bundle、显示服务条款（`~/.android/cli/tos_displayed`） |
| `android info sdk` | 输出 SDK 路径 |
| 锁文件与发现文件 | 正常停止后 `multiinstance.lock` 仍然存在；被强杀后 `pid_<pid>.ini` 与 `*.lock` 会残留，直到下次启动才被清理。**两者都不能单独作为“运行中”的依据**，需要确认 PID 存活 |
| 发现文件内容 | `~/Library/Caches/TemporaryItems/avd/running/pid_<pid>.ini`：`avd.id`、`avd.name`、`port.serial`、`port.adb`、`grpc.port`、`grpc.token`、`grpc.jwks`、`cmdline`、`emulator.version` 等 |
| 脱离调用方启动 | 以普通后台进程（`nohup … &`）启动的模拟器，会在父 shell 结束时被一并杀掉；改为新会话（`start_new_session`）后正常存活 |

## 3. 官方文档与社区资料

- 官方文档已将 `avdmanager` 标为弃用，推荐改用 `android emulator`（[avdmanager](https://developer.android.com/tools/avdmanager)）。
- `~/.androidrc` 中的参数会自动加到每次 `android` 调用上，例如 `--sdk=<path>`（[Android CLI 概览](https://developer.android.com/tools/agents/android-cli)）。
- `--no-metrics` 可以关闭 Android CLI 的数据收集。
- Known issues：Windows 上 `android emulator` 子命令当前禁用。
- [android-emulator-rs](https://github.com/rust-mobile/android-emulator-rs)（crate `android-emulator`）：Rust 实现的模拟器 gRPC 客户端，含预生成的协议绑定，可以启动、发现模拟器，支持 JWT 认证。
- 模拟器 gRPC 接口（`emulator_controller.proto`、`snapshot_service.proto`）提供快照、虚拟机状态、截图、输入等能力，官方标注为实验性。

## 4. 2026-09-29 实验记录

### 4.1 操作

按时间顺序：

1. 记录基线：AVD 目录、SDK 目录、`android sdk list`、`android emulator list --long`、`adb devices`、磁盘空间。
2. 用不存在的参数调用 `android emulator remove/start/stop/create`、`android sdk remove/list/install`、`android info`，记录退出码与输出。
3. `android emulator create medium_phone`，得到 `medium_phone`；再次执行，报已存在。
4. 手工把 `medium_phone` 改为实验 AVD 1（文件重命名 + 改写路径与 `AvdId`、显示名）。无窗口启动两次（第一次随 shell 退出被杀，第二次改用新会话），用 `android emulator stop` 停止。
5. `android sdk install system-images/android-35/google_apis/arm64-v8a`（后台运行）。
6. 同时用 `android --sdk=<临时空目录> emulator create small_phone` 测试空 SDK，60 秒后终止，确认没有残留进程。
7. 再次 `create medium_phone` 并改为实验 AVD 2，把镜像改写为 android-35 google_apis，启动验证后用 `adb emu kill` 停止。
8. 再次 `create medium_phone` 并改为实验 AVD 3，显示名改为“测试 三号”，屏幕改为 1600×900 / 280 dpi，内存 4096 MB，6 核，横屏；启动验证后用 `adb emu kill` 停止。

### 4.2 清理

| 实验产生的内容 | 清理方式 | 状态 |
| --- | --- | --- |
| 实验 AVD 1、2、3（各约 900 MB） | `android emulator remove <id>` | 已清理 |
| 镜像 `system-images/android-35/google_apis/arm64-v8a`（3.8 GB） | `android sdk remove …`，再删除留下的空目录 `system-images/android-35/` | 已清理 |
| 临时空 SDK 目录（下载了一半的依赖和许可文件） | `rm -rf` | 已清理 |
| emulator、platform-tools、platforms/android-36 的 `package.xml` 被改写 | 未还原：只是元数据，内容与包版本一致 | 保留 |
| `<sdk>/.sdk/` 下的安装状态与仓库清单缓存 | 未还原：Android CLI 自己的状态，已随 `sdk remove` 更新 | 保留 |
| `~/.android/modem-nv-ram-5554`、`emu-last-feature-flags.protobuf`、`emu-update-last-check.ini`、`cli/analytics/*` | 未还原：模拟器与 CLI 的常规运行文件，Android Studio 下同样会产生 | 保留 |
| adb server | 实验前已在运行，未停止 | 保留 |

清理后：AVD 目录只剩基线中用户自己的 AVD，`android sdk list` 与基线一致，没有运行中的模拟器。

## 5. 未解决

- 下载总大小从哪里拿：`<sdk>/.sdk/objects/` 里的仓库清单是二进制格式；Google 公开的仓库 XML（`sys-img2-*.xml`）有 `<size>` 字段，需要确认与 Android CLI 下载的归档一致。
- 取消 `android sdk install` 后，`.part` 文件是否会被下次运行清理或续传。
- 已经启动过的 AVD 再改写镜像（已有 `userdata-qemu.img`）是否可用。
- `android sdk install` 在许可文件不存在时是否自动写入。
- `cmdline-tools` 路径尚未实测。
