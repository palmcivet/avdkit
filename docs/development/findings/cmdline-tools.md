# cmdline-tools 实测行为

实测环境：Podman Linux arm64 容器（Ubuntu 24.04，Eclipse Temurin OpenJDK `17.0.16`），`cmdline-tools` `20.0`（build `14742923`）与 `23.0`（build `16111833`）。

## 分发

### 两个版本

- `cmdline-tools` `20.0` 的 `bin/sdkmanager` 与 `bin/avdmanager` 均为启动 JVM 的 POSIX `sh` 脚本，分别加载 `lib/sdkmanager-classpath.jar` 与 `lib/avdmanager-classpath.jar`。
- `cmdline-tools` `23.0` 移除了 `lib/sdkmanager-classpath.jar`，附带 `bin/android` 二进制（Linux 包内为 x86_64 ELF），并将 `bin/sdkmanager` 改为调用 `android --sdk=<SDK> sdk ...` 的兼容 shell 脚本；`bin/avdmanager` 仍为启动 `com.android.sdklib.tool.AvdManagerCli` 的 Java 脚本。

### Java

#### `avdmanager` 脚本

- `avdmanager` 启动脚本按以下顺序定位并校验 Java：
  - `JAVA_HOME` 非空时使用 `$JAVA_HOME/bin/java`，不存在或不可执行时退出码为 `1`，stdout 输出 `ERROR: JAVA_HOME is set to an invalid directory: <path>`。
  - `JAVA_HOME` 为空时在 `PATH` 中查找 `java`，未找到时退出码为 `1`，stdout 输出 `ERROR: JAVA_HOME is not set and no 'java' command could be found in your PATH.`。
  - 未设置 `SKIP_JDK_VERSION_CHECK` 时解析 `$JAVACMD -version` 版本号，低于 JDK 17 时退出码为 `1`，stdout 输出 `This tool requires JDK 17 or later. Your version was detected as <ver>.`。

#### macOS 桩程序

- 未安装 JDK 的 macOS 主机自带 `/usr/bin/java` 桩程序，调用 `-version` 或 `-XshowSettings:properties -version` 时退出码为 `1`，stderr 输出 `The operation couldn’t be completed. Unable to locate a Java Runtime.`。

## `sdkmanager`

### 版本

- `20.0` 执行 `--sdk_root=<SDK> --version` 时 stdout 输出 `20.0`；遇到高版本 XML schema（如 Android CLI 生成的 v4/v5 `package.xml`）时 stderr 输出 `Warning: This version only understands SDK XML versions up to ...`。
- `23.0` 执行 `--version` 时每次都在 stderr 输出弃用警告（`WARNING: The SDK Manager CLI tool (sdkmanager) is deprecated...`），stdout 输出 `<version> (Android CLI)`（若同目录 `android` 无法执行则输出 `unknown (Android CLI)`，退出码仍为 `0`）。

### `--list`

- `20.0` 执行 `--sdk_root=<SDK> --list` 时：
  - stdout 先用 `\r` 刷新多段 `0%..100%` 进度条（`Loading package information...`、`Loading local repository...`、`Fetch remote repository...`、`Computing updates...`）。
  - 随后依次输出 `Installed packages:`（四列 `Path | Version | Description | Location`）、`Available Packages:`（三列 `Path | Version | Description`，包路径以 `;` 分隔）以及有可用更新时的 `Available Updates:`（三列 `ID | Installed | Available`）。

### 安装、删除与更新

- `20.0` 执行 `--install <不存在的包>` 时退出码为 `1`，stderr 输出 `Warning: Failed to find package '<pkg>'`。
- `20.0` 执行 `--uninstall <不存在的包>` 时**退出码为 `0`**，stderr 输出 `Warning: Unable to find package <pkg>`。
- `20.0` 在 `<sdk>/licenses/` 未接受对应许可且 stdin 关闭（EOF）时执行 `--install <pkg>`，**退出码仍为 `0`**，stdout 在许可正文后输出 `Accept? (y/N): Skipping following packages as the license is not accepted:` 与 `The following packages can not be installed since their licenses or those of the packages they depend on were not accepted:`，目标包不会被安装。
- `20.0` 的 `--update` 不接受包路径参数；传入 `<pkg>` 时退出码为 `1`，stderr 输出 `Error: Unknown argument "<pkg>"`。单独更新某个已安装包需使用 `--install <pkg>`。

## `avdmanager`

### 机型列表

- `avdmanager list device -c`（`--compact`）每行只输出一个机型 ID（`23.0` 共 96 个，部分 ID 含空格或括号，如 `Galaxy Nexus`、`4.65in 720p (Galaxy Nexus)`），不含显示名称。
- `avdmanager list device` 在 `Available devices definitions:` 标题后输出以 `---------` 分隔的完整条目，每条包含 `id: <序号> or "<机型 ID>"`、`Name: <显示名称>`、`OEM : <厂商>` 及可选 `Tag : <标签>`。

### 创建

`avdmanager create avd -n <id> -k "<system-image>" -d "<device>" -p "<dir>"`：

#### 写出的文件

- 遵守独立的 `ANDROID_AVD_HOME`，在 `<ANDROID_AVD_HOME>/<id>.ini` 写入 `avd.ini.encoding=UTF-8`、`path=<dir>` 与 `target=android-<api>`，不会写入 `ANDROID_USER_HOME/avd`，也不会创建或占用 `<device>.ini` / `<device>.avd`。
- 生成的 `<dir>/config.ini` 包含 `avd.id=<build>`、`avd.name=<build>`、`hw.device.name=<device>`、`image.sysdir.1=system-images/.../`、`PlayStore.enabled=no` 等硬件与镜像键值，默认不写 `AvdId` 与 `avd.ini.displayname`。

#### 元数据

- 校验本地 SDK 元数据：要求系统镜像目录下同时存在有效的 `package.xml` 与 `system.img`，且 `<sdk>/emulator/` 下存在 `package.xml` 与 `lib/hardware-properties.ini`；任一缺失时退出码为 `1`，stderr 分别输出 `Error: Package path is not valid...`、`Error: Package ... contains no system images...`、`Error: "emulator" package must be installed!` 或 `Error: "hardware-properties.ini" could not be read`。

#### 名称与机型

- 同名 AVD 已存在时退出码为 `1`，stderr 输出 `Error: Android Virtual Device '<id>' already exists.`；机型 ID 不存在时退出码为 `1`，stderr 输出 `Error: No device found matching --device <device>.`。

### 删除

- `avdmanager delete avd -n <id>` 会同时删除 `<ANDROID_AVD_HOME>/<id>.ini` 及其 `path=` 指向的数据目录，stdout 输出 `AVD '<id>' deleted.`，退出码为 `0`；目标不存在时退出码为 `1`，stderr 输出 `Error: There is no Android Virtual Device named '<id>'.`。
