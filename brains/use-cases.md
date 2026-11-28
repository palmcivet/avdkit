# 用例

收集调用方实际需要对 AVD 做的事，作为接口设计与验收的依据。来源见 `brains/prior-art.md`，“先例”列出提供该功能的代表项目，数量是调研时统计到的下限（共约 30 个应用、插件与工具）。

新用例按领域追加，编号不复用。

- [用例](#用例)
  - [调用方](#调用方)
  - [环境与 SDK](#环境与-sdk)
  - [镜像](#镜像)
  - [创建](#创建)
  - [编辑](#编辑)
  - [生命周期](#生命周期)
  - [快照](#快照)
  - [诊断](#诊断)
  - [多实例与自动化](#多实例与自动化)
  - [范围外](#范围外)

## 调用方

| 类型 | 典型诉求 |
| --- | --- |
| 桌面应用（菜单栏、管理器） | 列表与状态实时刷新；一键启动、停止；创建向导；复制、重命名；错误可读 |
| 编辑器插件、启动器 | 快速选择并启动；冷启动、清除数据；不阻塞界面 |
| 构建工具、测试框架 | 缺什么装什么；启动并等到真正可用；稳定停止；超时与重试 |
| CI | 无窗口；缓存快照；多实例并行；明确的退出码 |
| AI Agent、MCP 服务 | 幂等的“确保有一台在运行”；结构化错误和可选值提示 |

## 环境与 SDK

| 编号 | 用例 | 先例 |
| --- | --- | --- |
| ENV-1 | 自动找到 SDK（环境变量、默认路径），并允许调用方指定 | 约 18 个；约 13 个支持手动覆盖 |
| ENV-2 | 逐个检查工具是否可用，指出缺哪个、哪些不受支持（例如 `tools/bin`） | AvdBuddy、CoreDeck、emu、Caspian、MAUI |
| ENV-3 | 缺失时给出可执行的补救命令，或自动补齐 | MAUI、emu、avd-mcp |
| ENV-4 | 从零安装 SDK（`cmdline-tools` 或 Android CLI，必要时包括 JDK） | Caspian、CoreDeck、AndroidEmulatorPlus、acli、MAUI |
| ENV-5 | 查看并接受许可协议 | Caspian、AndroidEmulatorPlus、MAUI、CoreDeck |
| ENV-6 | 检查硬件加速 | Caspian、AndroidEmulatorPlus、Enmulator |
| ENV-7 | 遵守 `ANDROID_AVD_HOME`、`ANDROID_USER_HOME` 等 AVD 目录设置 | Caspian、Flutter、appium、Detox |
| ENV-8 | 磁盘占用：每台 AVD、镜像、剩余空间 | AvdBuddy、CoreDeck |
| ENV-9 | 导出诊断报告（环境、工具版本、最近的命令与输出） | AvdBuddy、AndroidEmulatorPlus |

## 镜像

| 编号 | 用例 | 先例 |
| --- | --- | --- |
| IMG-1 | 列出已安装镜像 | 7 |
| IMG-2 | 列出可安装镜像，可按 API、标签、ABI 过滤，默认只显示主机 ABI | 9 |
| IMG-3 | 安装镜像，报告进度，可以取消 | 9 |
| IMG-4 | 创建时自动安装缺失的镜像 | AvdBuddy、Caspian、avdctl、acli |
| IMG-5 | 删除镜像 | emu、MAUI、Android CLI |
| IMG-6 | 更新已安装的包 | 2 |

## 创建

| 编号 | 用例 | 先例 |
| --- | --- | --- |
| NEW-1 | 指定名称、机型、镜像创建 | 15，以及全部参考产品 |
| NEW-2 | 按形态选择机型：手机、平板、折叠屏、电视、手表、车机、桌面、XR | AvdBuddy、emu 等 5 个 |
| NEW-3 | 创建时指定内存、存储、SD 卡、设备外框、GPU 模式 | 5 |
| NEW-4 | 名称校验、自动命名、同名时提示 | 5 |
| NEW-5 | 取消进行中的创建并清理 | AvdBuddy |
| NEW-6 | 从模板或金版 AVD 批量创建 | AndroidEmulatorPlus、avdctl、Genymotion |

## 编辑

| 编号 | 用例 | 先例 |
| --- | --- | --- |
| EDIT-1 | 复制 AVD | 7，以及 Android Studio、Genymotion |
| EDIT-2 | 修改 AVD ID | AvdBuddy、AndroidEmulatorPlus |
| EDIT-3 | 修改显示名 | CoreDeck、AvdBuddy |
| EDIT-4 | 修改硬件：内存、CPU、屏幕尺寸与密度、方向、GPU、VM 堆 | 4，以及 Android Studio |
| EDIT-5 | 设置默认启动方式（快速启动 / 冷启动） | AndroidEmulatorPlus，以及 Android Studio、Genymotion |
| EDIT-6 | 扩大数据分区 | AndroidEmulatorPlus |
| EDIT-7 | 在访达中显示 AVD 目录、查看原始 `config.ini` | 2，以及 Android Studio |
| EDIT-8 | 检查并修复损坏的配置 | Caspian |
| EDIT-9 | 删除 AVD；运行中时拒绝或先停止 | 13；3 个会处理运行中的情况 |

## 生命周期

| 编号 | 用例 | 先例 |
| --- | --- | --- |
| RUN-1 | 列出 AVD 及其运行状态，区分开机中、就绪、卡死 | 约 27；6 个区分开机中与就绪 |
| RUN-2 | 运行中的 serial 与 AVD 互相对应 | 14 |
| RUN-3 | 启动，调用方退出后模拟器继续运行 | 约 27 |
| RUN-4 | 启动并等到可用 | 12 |
| RUN-5 | 冷启动 | 13 |
| RUN-6 | 清除数据后启动 | 10 |
| RUN-7 | 无窗口启动 | 9 |
| RUN-8 | 启动参数：无音频、GPU 模式、代理、DNS、摄像头、网络速度与延迟、区域设置 | 3–5 个不等 |
| RUN-9 | 保存常用启动参数作为默认值 | MiniSim、CoreDeck 等 6 个 |
| RUN-10 | 停止，并确认已经退出；无响应时强制停止 | 约 23；3 个区分优雅与强制 |
| RUN-11 | 停止全部 | 3 |
| RUN-12 | 启动失败时给出原因（参数错误、GPU、加速、残留锁、已在运行） | Caspian、BootBar、Flutter、DiemasMichiels |
| RUN-13 | 聚焦已在运行的模拟器窗口 | MiniSim、Expo |

## 快照

| 编号 | 用例 | 先例 |
| --- | --- | --- |
| SNAP-1 | 列出、保存、加载、删除命名快照 | AndroidEmulatorPlus、android-avd-cli，以及 Genymotion |
| SNAP-2 | 启动时控制快照：不加载、不保存 | 7 |
| SNAP-3 | 强制停止或修改镜像后使快速启动快照失效 | Enmulator、Caspian、avdroot |
| SNAP-4 | CI 中缓存开机后的快照供后续运行使用 | android-emulator-runner、Gradle Managed Devices |

## 诊断

| 编号 | 用例 | 先例 |
| --- | --- | --- |
| DIAG-1 | 查看模拟器进程自身的日志 | Caspian、CoreDeck、avdctl |
| DIAG-2 | 把底层工具的错误映射为原因与补救命令 | emu、MAUI、avd-mcp |
| DIAG-3 | 启动前检查主机资源（内存、磁盘） | Caspian |

## 多实例与自动化

| 编号 | 用例 | 先例 |
| --- | --- | --- |
| MULTI-1 | 同一 AVD 或多个克隆并行运行，端口不冲突 | avdctl、Detox、Enmulator、android-apps-manager 等 5 个 |
| MULTI-2 | 写时复制克隆，节省磁盘与时间 | android-apps-manager（APFS）、avdctl（QCOW2） |
| MULTI-3 | 非交互接口：库、JSON 命令行、REST / JSON-RPC | Enmulator、avdctl、MAUI、mobilecli |
| MULTI-4 | 幂等地确保某台 AVD 正在运行，已在运行则直接返回 | avd-mcp、Maestro、Detox |
| MULTI-5 | 多个进程同时使用时互不干扰 | Detox（设备注册表 + 文件锁） |

## 范围外

以下用例在调研中常见，但属于通用 adb 交互或 UI 自动化，不在本项目范围内：日志（logcat）、截图与录屏、安装与管理 APK、UI 树与输入事件、文件传输、深度链接、权限、代理证书、root 与 Magisk、设备身份伪装、GPS 与电池等传感器模拟。
