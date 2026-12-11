# Android CLI 模拟器与 AVD 行为

实测环境：macOS arm64，Android CLI `1.0.15985488`（launcher `1.0.16261425`）、emulator `37.1.11`、platform-tools `37.0.1`。

## 子命令

仅提供 `create <profile>`、`start [--cold]`、`stop`、`list [--long]`、`remove [--force]` 五个子命令。不支持重命名。创建时不能指定设备 ID、系统镜像或硬件参数。

### `create`

- `create --list-profiles` 返回 6 个固定档位：`small_phone`、`medium_phone`、`medium_tablet`、`small_desktop`、`medium_desktop`、`large_desktop`。
- `create <profile>` 生成的 AVD ID 与档位名相同（如 `medium_phone`），显示名为 `Medium Phone`，`config.ini` 中写入的 `AvdId=Medium_Phone` 与文件名不一致。
- 同一档位再次执行 `create` 会失败，退出码为 `0`，stderr 输出 `AVD <profile> already exists`。
- 本机已有兼容系统镜像时直接复用（耗时约 0.5 秒），不触发下载；SDK 目录为空时自动下载 `platform-tools`、`emulator` 等依赖，并无提示写入 `licenses/android-sdk-license`。

### `list`

- `list --long` 对运行中的设备显示 `Online` 与 serial；支持输出中文等 CJK 显示名，但表格按字符数而非终端显示宽度补齐，CJK 名称会导致后续列错位。

### `start` 与 `stop`

- `start` 阻塞至开机完成（仅提供 `--cold` 选项）；`stop <id>` 阻塞至模拟器进程退出（约 3 秒），期间在 stdout 以 `\r` 刷新倒计时。

## 改写文件

### ID

- 修改 AVD ID：重命名 `<id>.ini` 与 `<id>.avd/`，改写 `.ini` 的 `path`、`path.rel` 与 `config.ini` 的 `AvdId` 后，`emulator -list-avds` 与 `android emulator list` 均可识别，且模拟器可正常启动。

### 系统镜像

- 首次启动前改写系统镜像：将 `android-36` Google Play 改为 `android-35` Google APIs，需同步更新 `image.sysdir.1`、`tag.id`、`tag.ids`、`tag.display`、`tag.displaynames`、`PlayStore.enabled` 与 `target`（`config.ini` 与 `<id>.ini` 各一处）；启动后 `ro.build.version.sdk=35`。

### 硬件

- 自定义屏幕与硬件：修改 `hw.lcd.width`、`hw.lcd.height`、`hw.lcd.density`、`hw.ramSize`、`hw.cpu.ncore`、`hw.initialOrientation` 均在启动后生效；保持 `hw.device.hash2` 不变不影响启动。

### `config.ini`

- 模拟器启动与运行不会改写 `config.ini`，仅在 `.avd/` 下新增运行时文件（`hardware-qemu.ini`、`emulator-user.ini`、磁盘镜像等）。

## 进程

### 脱离父进程

- 脱离父进程启动：以普通后台方式（`nohup … &`）启动的模拟器会在父 shell 结束时被一并终止；改为新会话（`start_new_session` / `setsid`）后在父进程退出后正常存活。

### 发现文件与锁

- 发现文件：macOS 下位于 `~/Library/Caches/TemporaryItems/avd/running/pid_<pid>.ini`，记录 `avd.id`、`avd.name`、`port.serial`、`port.adb`、`grpc.port`、`grpc.token`、`grpc.jwks`、`cmdline`、`emulator.version` 等键值。
- 锁文件与发现文件残留：正常停止后 `.avd/multiinstance.lock` 仍保留；进程被强杀后 `pid_<pid>.ini` 与 `*.lock` 均会残留至下次启动才清理，不能单独作为运行中的依据。

### `adb emu kill`

- `adb emu kill` 立即返回 `OK: killing emulator, bye bye`，模拟器进程约 2 秒后退出。
