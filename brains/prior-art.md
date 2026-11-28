# 同类项目调研

调研日期：2026-09-29。项目状态、行号链接以当天为准；社区报告的工具问题未经本项目实测，实测结果以 `docs/findings/` 为准。

- [同类项目调研](#同类项目调研)
  - [1. 结论](#1-结论)
  - [2. 项目清单](#2-项目清单)
    - [2.1 库](#21-库)
    - [2.2 构建工具、测试框架与 CI](#22-构建工具测试框架与-ci)
    - [2.3 桌面应用与编辑器插件](#23-桌面应用与编辑器插件)
    - [2.4 命令行与 TUI](#24-命令行与-tui)
    - [2.5 Agent 与 MCP 服务](#25-agent-与-mcp-服务)
    - [2.6 参考产品](#26-参考产品)
  - [3. 各环节的做法](#3-各环节的做法)
  - [4. 社区报告的工具问题](#4-社区报告的工具问题)

## 1. 结论

没有项目覆盖本项目的全部范围。几乎所有项目都直接调用 `sdkmanager`、`avdmanager`、`emulator`、`adb`，各自重写“创建 → 脱离启动 → 等待开机 → `adb emu kill`”这一套流程。

- **Android CLI**：只找到两个基于它的项目，一个 Gradle `Exec` 封装（[ClankerGuru/android-cli](https://github.com/ClankerGuru/android-cli)），一个 Raycast 扩展（用于截图、文档，不用于模拟器）。另有一个 Rust 重写版（[android-cli-rust](https://github.com/Freedom0925/android-cli-rust)）。
- **能力查询**：Skip、xbuild、MAUI CLI、emu 等提供 `doctor` / `--check`，但输出是给人看的文本；只有 [.NET MAUI CLI](https://github.com/dotnet/maui-labs/tree/main/src/Cli) 的 `--json` 带稳定错误码和可自动执行的补救命令，最接近本项目的“原因 + 补救”模型。
- **稳定错误码**：[android-emu-agent](https://github.com/alehkot/android-emu-agent)、[avd-mcp](https://github.com/jramalho/avd-mcp)、MAUI CLI 有，其余直接透传 stderr。
- **组合操作与补偿**：没有项目提供带预检和回滚的重命名、复制、编辑。AvdBuddy 的重命名在移动目录失败时会回滚，是唯一的例子。
- **策略中立**：几乎所有项目都写死了许可接受（`yes |` 或往 stdin 写 N 个 `y`），appium-adb 还会清空全局的 `~/.emulator_console_auth_token`。
- **Swift**：没有 Swift 库。Swift 写的都是应用（AvdBuddy、EmuHub、BootBar、MiniSim）和 Skip 的命令行。

与本项目最接近的：

| 项目 | 重叠 | 缺少 |
| --- | --- | --- |
| [avdctl](https://github.com/forkbombeu/avdctl)（Go，AGPL-3.0） | 库 + 命令行；镜像、创建、生命周期、基于 QCOW2 的克隆 | Android CLI、能力矩阵 |
| [android-device-manager](https://github.com/jwoirhaye/android-device-manager-python)（Python） | 带类型的创建与启动配置、名称校验、端口分配 | SDK 包、快照、Android CLI |
| [android-emulator](https://github.com/rust-mobile/android-emulator-rs)（Rust，MIT/Apache-2.0） | 启动、发现、gRPC 控制、进程组终止 | SDK 包、AVD 增删改；可作为运行时通道的依赖 |
| [AvdBuddy](https://github.com/alexstyl/avdbuddy)（Swift 应用，MIT） | 同为 macOS 优先；创建、复制、重命名、删除、SDK 探测 | 不是库；硬编码 `~/.android/avd`；不等待开机 |
| [Caspian Emulator](https://github.com/CaspianTools/caspian-emulator)（VS Code，MIT） | 实现最完整：保留格式的原子 ini 改写、四态就绪判断、GPU 回退、停止后确认 | 不是库 |
| [android-emulator-runner](https://github.com/ReactiveCircus/android-emulator-runner)、[Gradle Managed Devices](https://developer.android.com/studio/test/gradle-managed-devices) | CI 场景的事实标准 | 不可复用 |

## 2. 项目清单

范围：P = SDK 包，A = AVD 增删改查，L = 模拟器生命周期，S = 快照，C = 环境检查。

### 2.1 库

| 项目 | 语言 | 范围 | 调用 | 值得参考 |
| --- | --- | --- | --- | --- |
| [android-emulator](https://github.com/rust-mobile/android-emulator-rs) | Rust | A（仅列表）、L | `emulator`、adb 协议、gRPC | 通过控制台 `avd discoverypath` 取发现文件路径，不写死目录；gRPC `getStatus().booted` 判断开机；`setVmState(SHUTDOWN)` 优雅关机；Unix 进程组 / Windows Job Object 强杀；JWT 认证 |
| [adb_client](https://github.com/cocool97/adb_client) | Rust | adb | adb 协议 | 不起 `adb` 进程即可查询设备、执行 `getprop`、连接控制台 |
| [android-sdkmanager-rs](https://docs.rs/crate/android-sdkmanager-rs/latest) | Rust | P | 自行下载 | 自己实现 SDK 仓库协议（本项目的非目标） |
| [cargo-mobile2](https://github.com/tauri-apps/cargo-mobile2) | Rust | A（列表）、L | `emulator` | 过滤 `-list-avds` 中的 `INFO \|` 等日志行 |
| [avdctl](https://github.com/forkbombeu/avdctl) | Go | P、A、L、C | 全部 + 直接写 `config.ini` | 金版 AVD + QCOW2 叠加层克隆，用于并行运行 |
| [go-adbtest](https://pkg.go.dev/github.com/GyldendalDigital/go-adbtest/ui) | Go | A、L、C | 全部 | 明确区分 AVD ID、机型 ID、adb serial |
| [bitrise go-android](https://github.com/bitrise-io/go-android) | Go | P、A、L | 全部 | 扫描模拟器输出中的故障特征并重试启动；启动前后比对设备列表找到新 serial |
| [mobilecli](https://github.com/mobile-next/mobilecli) | Go | L | adb、emulator、simctl | JSON-RPC over HTTP/WebSocket，有 [OpenRPC 规范](https://github.com/mobile-next/mobile-openrpc/blob/main/mobilecli/openrpc.md)，可参考服务模式 |
| [appium-adb](https://github.com/appium/appium-adb) | TS | A（列表）、L | `emulator`、`adb`、控制台 | 最严格的 adb 就绪判断（见 [3](#3-各环节的做法)）；`-delay-adb` 的版本条件；adb 调用默认 20 秒超时，遇到 `protocol fault` 重试一次 |
| [andromatic](https://github.com/tweaselORG/andromatic) | TS | P、A | `sdkmanager`、`avdmanager`、`emulator` | 自带独立的 `ANDROID_HOME`，缺 Java 时自动下载 |
| [@wtto00/android-tools](https://github.com/wtto00/android-tools) | TS | P、A、L | 全部 | 工具路径可配置 |
| [android-device-manager](https://github.com/jwoirhaye/android-device-manager-python) | Python | A、L | `avdmanager`、`emulator`、`adb` | 上下文管理器：创建 → 启动 → 使用 → 销毁 |
| [android-emu-agent](https://github.com/alehkot/android-emu-agent) | Python | L、S | `emulator`、`avdmanager`、adb | `--json` 输出与稳定错误码 |
| [F-Droid sdkmanager](https://gitlab.com/fdroid/sdkmanager) | Python | P | 自行下载 | 许可协议的本质：`licenses/<名称>` 文件里写入许可文本的哈希 |

### 2.2 构建工具、测试框架与 CI

| 项目 | 范围 | 值得参考 |
| --- | --- | --- |
| [Flutter tools](https://github.com/flutter/flutter/blob/master/packages/flutter_tools/lib/src/android/android_emulator.dart) | A、L | 用正则 `^[A-Za-z0-9_.-]+$` 过滤 `-list-avds`；通过 `<id>.ini` 的 `path=` 找 AVD 目录；显示名缺省时把 ID 中的 `_` 换成空格；启动后 3 秒内退出视为失败；识别“同一 AVD 多实例”错误并指出残留的 `*.lock` |
| [Expo CLI](https://github.com/expo/expo/blob/main/packages/%40expo/cli/src/start/platforms/android/emulator.ts) | A（列表）、L | `detached + stdio:'ignore' + unref()`；开机期间 adb 断连视为暂时状态；解析 `adb devices -l` 时跳过 `\.cpp:\d+` 调试行，识别两个词的状态 `no permissions` |
| [React Native CLI](https://github.com/react-native-community/cli/blob/main/packages/cli-platform-android/src/commands/runAndroid/tryLaunchEmulator.ts) | L | 端口从 5554 起按 2 递增；“就绪”只看设备出现在 adb 中，判断偏弱 |
| [Detox](https://github.com/wix/Detox/tree/master/detox/src/devices/allocation/drivers/android/emulator) | L | 默认 `-read-only` 支持同一 AVD 多实例；随机偶数端口并绑定验证；跨进程的设备注册表 + 文件锁，启动时清理属主进程已退出的条目；停止后用 `adb get-state` 确认 |
| [Maestro](https://github.com/mobile-dev-inc/maestro/blob/main/maestro-client/src/main/java/maestro/device/DeviceService.kt) | P、A、L | 复用已在运行的 AVD；就绪 = `sys.boot_completed` + `settings list global` 成功 + `pm get-max-users` 成功 |
| [Ionic native-run](https://github.com/ionic-team/native-run) | A、L | 带类型地解析 `<id>.ini` 与 `config.ini`；内置模板，不用 `avdmanager` 也能创建 |
| [android-emulator-runner](https://github.com/ReactiveCircus/android-emulator-runner) | P、A、L | CI 事实标准；向 `config.ini` 追加硬件键（会产生重复键）；检查 `/dev/kvm` 可读写 |
| [Gradle Managed Devices](https://developer.android.com/studio/test/gradle-managed-devices) | P、A、L、S | 零状态快照在多次运行间恢复；镜像来源 `google` / `google-atd` / `aosp` / `aosp-atd`；16 KB 页对齐 |
| [bitrise steps-avd-manager](https://github.com/bitrise-steplib/steps-avd-manager) | P、A、L | 标签 `google_apis_ps16k` 对应 16 KB 页 |
| [Skip](https://github.com/skiptools/skipstone) | P、A、L、C | Swift 生态唯一的先例（命令行）；把上次使用的 AVD 名存在 UserDefaults，Linux 上丢失（[#202](https://github.com/skiptools/skipstone/issues/202)） |
| [google/android-emulator-container-scripts](https://github.com/google/android-emulator-container-scripts) | P、L | 手写 `.ini` 与 `config.ini` 模板；启动前删除残留的 `*.lock`；控制台只在提供令牌时暴露 |
| [budtmo/docker-android](https://github.com/budtmo/docker-android) | A、L | `avdmanager create -p` 把 AVD 放到自定义目录；开机后处理“无响应”弹窗 |
| [fastlane android_emulator](https://github.com/NovatecConsulting/fastlane-plugin-android_emulator)、[CircleCI android orb](https://circleci.com/blog/building-android-on-circleci/)、[Jenkins android-emulator](https://plugins.jenkins.io/android-emulator) | A、L、S | 见 [4](#4-社区报告的工具问题) 中的问题 |

### 2.3 桌面应用与编辑器插件

| 项目 | 平台 | 值得参考 |
| --- | --- | --- |
| [AvdBuddy](https://github.com/alexstyl/avdbuddy) | macOS，Swift | SDK 顺序：保存的覆盖 → `ANDROID_SDK_ROOT` → `ANDROID_HOME` → 默认路径，取工具齐全的第一个；拒绝 `tools/bin`；serial → AVD 名先用 `getprop ro.boot.qemu.avd_name`，再退到 `emu avd name`；复制与重命名全部按文件完成并清理运行时文件；可导出诊断报告 |
| [EmuHub](https://github.com/mchigangawa/EmuHub) | macOS 菜单栏 | 扫描 `system-images/*/*/*/source.properties` 列出已安装镜像，不起进程；运行中禁止删除 |
| [BootBar](https://github.com/dipendra-sharma/BootBar) | macOS 菜单栏 | `adb devices` 中 `offline` 视为开机中；`emu avd name` 加 3 秒超时（控制台可能挂住）；启动后 2 秒内退出就把 stderr 作为错误 |
| [MiniSim](https://github.com/okwasniewski/MiniSim) | macOS 菜单栏 | 可编辑的默认启动参数；按 Cmd+Q 退出会在 stderr 输出 `unexpected system image feature string`，需要忽略 |
| [Caspian Emulator](https://github.com/CaspianTools/caspian-emulator) | VS Code | 输出写到按 AVD 分的日志文件，避免管道写满阻塞模拟器；四态就绪（离线 / 开机中 / 就绪 / 卡死）；`emu kill` 后确认 serial 消失，否则强杀并提示下次冷启动；GPU 按日志特征逐级回退；保留格式、去重、原子替换的 ini 写入；启动前检查主机内存 |
| [DiemasMichiels/emulator](https://github.com/DiemasMichiels/emulator) | VS Code | 识别 `Running multiple emulators with the same AVD` |
| [CoreDeck](https://github.com/devmuaz/CoreDeck) | 三平台，C++ | 约 50 个启动参数；健康检查覆盖 SDK、工具、JDK、许可、磁盘；自己指定 `-port` 以追踪实例；控制台 `auth` 后 `kill` |
| [Enmulator](https://github.com/engnzdl/enmulator) | 三平台，Tauri | 给 CI 用的 REST 接口；停止前删除 `default_boot` 快照；在系统内设置 HTTP 代理 |
| [AndroidEmulatorPlus](https://github.com/SysAdminDoc/AndroidEmulatorPlus) | Windows | 重命名用官方 `avdmanager move avd -n OLD -r NEW`；快照保存 / 加载用 `adb emu avd snapshot`，列表与删除直接操作 `snapshots/` 目录；Git Bash 下需要 `MSYS_NO_PATHCONV=1` |
| [simvyn](https://github.com/pranshuchittora/simvyn) | Node + Web | 注释称 adb 35.x 上 `emu avd name` 可能返回空 |
| Raycast [Android](https://github.com/raycast/extensions/tree/main/extensions/android)、[Simulator Manager](https://www.raycast.com/pauloedurezende/simulator-manager) | macOS | 前者查找 `android` 的位置：`/usr/local/bin`、`/opt/homebrew/bin`、`~/.local/bin`；后者用 `emu avd pid` 与 `ps` 对应进程 |
| [adb-alfred](https://github.com/zjn0505/adb-alfred) | Alfred | 修饰键切换冷启动、清除数据 |

### 2.4 命令行与 TUI

| 项目 | 语言 | 值得参考 |
| --- | --- | --- |
| [emu](https://github.com/wasabeef/emu) | Rust TUI | 先优雅关机（`ACTION_SHUTDOWN` 广播、`reboot -p`），再退到 `emu kill`；把 stderr 特征映射成补救命令 |
| [acli](https://github.com/ErikHellman/cli-for-android) | Go | `avd start --wait-boot`、`sdk bootstrap` |
| [android-avd-cli](https://github.com/overtimepog/android-avd-cli) | Python | 快照子命令；可执行文件也叫 `android`，与 Google 的 CLI 冲突 |
| [android-apps-manager](https://github.com/SimStm/android-apps-manager) | Bun | macOS 上用 APFS `cp -c` 写时复制克隆 AVD |
| [avdroot](https://pkg.go.dev/github.com/ejfkdev/avdroot) | Go | 快照会恢复修改前的 ramdisk，改动镜像后必须 `-no-snapshot` |

### 2.5 Agent 与 MCP 服务

[avd-mcp](https://github.com/jramalho/avd-mcp)、[android-mcp-server](https://github.com/martingeidobler/android-mcp-server)、[android-computer-use-mcp](https://github.com/sednalabs/android-computer-use-mcp)、[@asjackson/androidbuild-mcp](https://www.npmjs.com/package/@asjackson/androidbuild-mcp)、[adb-mcp](https://github.com/iksnerd/adb-mcp) 等。生命周期部分都是“列出 → 启动并等待 → 停止”，其余是 UI 自动化。值得参考的是 avd-mcp 的结构化错误（找不到 AVD 时给出最接近的名称和可选列表）和“确保有一台在运行”的幂等语义。[mobile-mcp](https://github.com/mobile-next/mobile-mcp) 不管理 AVD，要求用户先自己启动。

### 2.6 参考产品

- **Android Studio Device Manager**：复制、清除数据、冷启动、在磁盘上显示、编辑；硬件档案可以新建、克隆、导入导出；AVD 属性包括方向、摄像头、网络速度与延迟、图形模式、启动方式、CPU、内存、VM 堆、内部存储、SD 卡、设备外框、键盘。
- **Genymotion `gmtool admin`**：`create`、`edit`、`clone`、`factoryreset`、`start --coldboot`、`stop`、`stopall`、`list --running|--off`、`details`、`hwprofiles`、`osimages`、`logzip`。
- **Android CLI**：`emulator create [--list-profiles]`、`start [--cold] [--headless]`（阻塞到开机）、`stop`、`list`、`remove`；`sdk install|list|remove|update`。

## 3. 各环节的做法

| 环节 | 常见做法 | 更可靠的做法 |
| --- | --- | --- |
| SDK 探测 | `ANDROID_HOME` → `ANDROID_SDK_ROOT` → 平台默认路径；少数项目把 `ANDROID_SDK_ROOT` 放前面 | 候选路径逐个验证工具齐全（AvdBuddy、BootBar）；最后沿 PATH 上的 `adb` 反推 SDK 根目录（Flutter） |
| `cmdline-tools` 定位 | `latest/bin` → 按版本号降序的其他目录 → `tools/bin` | 按版本号而不是字符串排序（Flutter） |
| AVD 目录 | `ANDROID_AVD_HOME` → `ANDROID_EMULATOR_HOME` / `ANDROID_SDK_HOME` + `/.android/avd` → `~/.android/avd`；AvdBuddy 硬编码 | 没有项目考虑 `ANDROID_USER_HOME`；AVD 所在目录必须读 `<id>.ini` 的 `path=`，不能假设 `<id>.avd` 就在旁边（`avdmanager -p` 会放到别处） |
| AVD 列表 | `emulator -list-avds`，按“含空格”或严格正则过滤日志行 | 直接读 `*.ini`（appium、AvdBuddy、Flutter） |
| ini 解析 | 多数自己写 | 只按第一个 `=` 拆分（Flutter 的 `split('=')` 会截断含 `=` 的值）；替换而不是追加（CI 工具会留下重复键）；保留行序、注释、换行符，原子替换（Caspian） |
| 运行检测与 serial 映射 | `adb devices` 中的 `emulator-<端口>`，再用 `emu avd name` 取名 | `getprop ro.boot.qemu.avd_name` 优先（`emu avd name` 可能为空或挂住）；控制台 `avd discoverypath` 取发现文件，其中有 gRPC 端口、令牌、AVD 目录、命令行；自己启动的实例通过 `-port` / `-grpc` 对应 |
| 开机判断 | `sys.boot_completed == 1` | 再加服务或包管理器探测：`service list` 含 `activity`、`package`、`window`（appium），或 `pm path android` 成功（Caspian）；gRPC `booted`；开机期间的 adb 错误视为“尚未就绪”；不要依赖 `init.svc.bootanim`（见 [4](#4-社区报告的工具问题)） |
| 启动 | 脱离父进程，丢弃输出 | 输出写日志文件或持续读取，避免管道写满阻塞；启动后短时间内退出视为失败，并把 stderr 作为原因 |
| 启动失败的特征 | — | `invalid command-line parameter`；`Running multiple emulators with the same AVD`（残留 `*.lock`）；`There's another emulator instance running with the current AVD` |
| 停止 | `adb -s <serial> emu kill` | 之后轮询确认设备消失（appium、Detox、BootBar）；仍在则强杀进程组；强杀后下次应冷启动（Caspian） |
| 控制台认证 | 走 `adb emu`，或读 `~/.emulator_console_auth_token` 发送 `auth` | 不能清空令牌文件（appium 的做法会影响本机所有模拟器） |
| 创建 | `avdmanager create avd -n -k -d`，stdin 写 `no\n` | 机型不存在时去掉 `-d` 重试并自行写硬件键（Caspian、emu） |
| 复制与重命名 | 复制或移动目录，改写 `path=`、`path.rel=`、`AvdId=`、`avd.ini.displayname=` | 删除运行时文件：`hardware-qemu.ini`、`multiinstance.lock`、`running.lock`、`read-snapshot.txt`、`emu-launch-params.txt`、`tmpAdbCmds*`、`*.qcow2`、`snapshots/`；写时复制（APFS `cp -c`、QCOW2 叠加层） |
| 镜像安装与许可 | `yes \| sdkmanager --licenses`，或向 stdin 写 N 个 `y` | 检查 `licenses/` 下的哈希文件（Flutter、F-Droid） |
| 安装进度 | 没有项目解析进度，只转发原始输出或丢弃 | — |
| 端口与多实例 | 5554 起按 2 递增 | 绑定验证端口可用（Detox）；同一 AVD 多实例用 `-read-only` |
| 超时 | 部分循环没有截止时间 | 每次工具调用都设超时；超时后 SIGTERM → SIGKILL（Expo） |

## 4. 社区报告的工具问题

尚未实测。实测后写入 `docs/findings/`。

- **Android CLI 的分发**：`cmdline-tools` 22.0 起在 `cmdline-tools/latest/bin/` 下附带 `android`；另有独立安装脚本 `dl.google.com/android/cli/latest/<os_arch>/install.sh`（[actions/runner-images#14484](https://github.com/actions/runner-images/issues/14484)）。
- **`cmdline-tools` 23 的 `sdkmanager`**：每次运行输出弃用警告；`--version` 输出带 `(Android CLI)` 后缀；`--list` 可能输出 `/` 分隔的包路径，但 `avdmanager -k` 仍要求 `;` 分隔；进度用 CR 刷新，需要设置 `COLUMNS` 才会及时输出（[CoreDeck](https://github.com/devmuaz/CoreDeck) 源码注释）。
- **许可提示变化**：新版 `cmdline-tools` 输出 `--licenses option is no longer needed`，旧的 `N of M SDK package licenses not accepted` 匹配不再可靠（[flutter#191487](https://github.com/flutter/flutter/issues/191487)）。
- **旧版 `cmdline-tools` 的 `Major.Minor` 包**：低于 20.0 的版本对 `android-37.0` 这类包写入 `target=android-0`，模拟器画面空白且不报错（[actions/runner-images#14484](https://github.com/actions/runner-images/issues/14484)）。
- **`cmdline-tools;latest` 的安装位置**：已有 `latest` 时装到 `latest-2`（同上）。
- **`yes | sdkmanager`**：在 `set -o pipefail` 下退出码为 141（SIGPIPE）（同上）。
- **API 36 与 `-no-boot-anim`**：`init.svc.bootanim` 不再被设置，等待它变成 `stopped` 会一直挂住（[CircleCI Discuss](https://discuss.circleci.com/t/starting-android-emulator-with-api-36-hangs-while-waiting-for-boot-animation-with-workaround/54823)）。
- **控制台认证**：启用强制认证后，未认证的 `kill` 会被静默拒绝（[JENKINS-35004](https://issues.jenkins.io/browse/JENKINS-35004)）。
- **`adb emu kill` 返回 OK**：只表示控制台接受了命令，卡死的系统可能继续运行（Caspian）。
- **`emulator -accel-check`**：诊断信息输出到 stdout，但退出码非零（Caspian、AndroidEmulatorPlus）。
- **`-delay-adb`**：需要 emulator ≥ 29.0.7 且镜像 API ≥ 28（appium-adb）。
- **Windows**：Android CLI 0.7 起在 Windows 上禁用 `emulator` 子命令。
