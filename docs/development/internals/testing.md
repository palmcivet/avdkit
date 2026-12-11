# 测试

本文说明测试固定了哪些契约，以及本机怎么执行。

## 契约

### 编译器与公共边界

workspace 的最低 Rust 版本是 1.80。
测试 CI 只对 `main` 的推送和 Pull Request 生效。
它在 macOS arm64（含 Swift 绑定）、Linux arm64 和 Linux x86_64 上，用稳定版工具链做格式检查、Clippy 和单元测试。
Linux x86_64 另用 Rust 1.80 和锁文件执行整个 workspace。
这一路同时检查最低版本，以及非 Arm64 主机返回 `platform_not_supported`。
本地开发只验证 macOS arm64。
不在 Windows 上编译或测试。

### 文档注释

Rust 调用方只依赖 `avdkit` 包。
公共模型定义在 `model`。
所以 `core` 和 `model` 都打开 `missing_docs`，缺文档就不能编译。

- 类型说明它在稳定契约里的职责
- 字段说明值从哪来
- 枚举变体说明这个状态或操作是什么
- 方法说明阻塞、异步、取消和返回值

其他 crate 是内部实现，不构成给调用方直接依赖的 Rust API。
只在平台内部使用的类型放在 `platform`，不放进 `model`。

会增加变体的公开枚举标 `non_exhaustive`。
新增变体用次版本号。见 [错误](../../reference/errors.md)。
workspace 里的匹配需要通配分支。
FFI 的映射见 [Swift 绑定](../../guide/swift.md)。

`Error` 把少见且较大的 `diagnostic` 装箱，使结构保持在 128 字节以内。
各 crate 都不关闭 Clippy 的 `result_large_err`。
`model` 里有测试钉住这个上限。

### JSON golden

golden 测试把确定的模型值格式化成 JSON，再和版本化文件逐字节比较。
当前覆盖：

- `CapabilityMatrix` 的可用与不可用
- `Plan`、步骤和补偿
- `Error`、失败步骤和底层诊断
- 快照、主机、设备和结果类型。见 `model` 的 JSON 契约测试。

golden 会抓住字段改名、标签、字段顺序和层级变化。
改公共格式时必须显式更新 fixture。

### Blocking

环境探测和 AVD 文件扫描含同步文件调用。
异步入口不在 Tokio worker 上直接做这些调用。

- `Kit::new_async` 和 `Kit::refresh` 用异步进程层做 shell 与工具探针，用 blocking pool 做平台和 SDK 文件探测。
- `list_devices`、`get_device` 和 `list_snapshots` 用 blocking pool 读 AVD 文件。
- blocking 任务完不成时映射为 `internal`。

`Kit::new` 在当前线程完成探测，给没有异步 runtime 的调用方。
异步调用方用 `Kit::new_async`。

## 本机执行

### 设备文件

单元测试只在临时目录里创建带 `test_avd_prefix()` 前缀的 AVD 索引和配置。
覆盖自定义路径、`path.rel`、字段映射、稳定排序、空目录、设备不存在，以及索引缺少路径。
结束后删除临时目录。
不读取、不改写用户已有的 AVD。

### macOS arm64

真实 Android 工具链测试默认不执行。
配置 `AVDKIT_INTEGRATION=1` 后，`avdkit` 的集成测试使用本机 Android CLI、emulator、adb，以及一个已经安装、且与主机 ABI 匹配的系统镜像：

```sh
AVDKIT_INTEGRATION=1 cargo test -p avdkit --test macos_arm64_integration -- --nocapture
```

#### 隔离目录

测试为 `ANDROID_USER_HOME` 和 `ANDROID_AVD_HOME` 创建独立临时目录，不读写调用方已有的 AVD。
Android CLI 会忽略单独的 `ANDROID_AVD_HOME`，所以必须同时隔离用户目录。
隔离目录只链接原用户目录里的 CLI bundle 和首次执行状态，避免重复下载或再次显示条款。
设备 ID 和临时目录使用由品牌常量派生的测试前缀。

#### 顺序

一次测试按这个顺序：

1. 查询 Android CLI 预设机型和已安装的系统镜像。
2. 阻断事务备份目录。确认 Android CLI 已经创建临时 AVD 之后，文件事务失败会补偿，并且不留残余。
3. 编译并执行正常的创建计划。
4. 从文件重新读这台设备。
5. 启动模拟器，并等待 adb 与 Android 服务就绪。
6. 再次启动，确认返回已有实例。
7. 停止模拟器，并确认已经离线。
8. 再次停止，确认仍然成功。
9. 删除 AVD，并确认查询返回 `device_not_found`。

测试作用域退出时，按 AVD ID 查找并停止残留的 emulator，再删除隔离目录。

#### 镜像

测试只使用已经安装的系统镜像。
它不隐式下载，也不接受许可。
没有兼容镜像时测试失败，并提示先安装镜像。
这样常规集成测试不会突然产生数 GB 的网络流量。

### cmdline-tools 容器

`avdmanager` 和 `sdkmanager` 的真实工具测试在 Podman 容器里做，避免在本机安装 JDK 和 cmdline-tools。
先启动装有 OpenJDK 17、cmdline-tools 和最小 SDK 元数据的容器，并挂上临时目录。
然后：

```sh
AVDKIT_CMDLINE_INTEGRATION=1 cargo test -p avdkit --test macos_arm64_integration cmdline_tools_container_integration -- --nocapture
```

可用 `AVDKIT_TEST_CONTAINER` 指定容器名。
测试构造指向容器内 `java`、`avdmanager`、`sdkmanager` 的隔离 SDK 和 `JAVA_HOME`。
顺序是：

1. 探测认出 `JAVA_HOME`，并把 `devices_profiles`、`devices_plan_create`、`devices_delete` 路由到 `avdmanager`。
2. `Kit::profiles` 返回 `avdmanager list device` 的机型目录和显示名。
3. 在独立的 `ANDROID_AVD_HOME` 下，已有同名档位 AVD `medium_phone` 时，用 `avdmanager` 按目标 ID 和 `-p` 创建另一台设备并改写硬件。不碰那台已有的档位 AVD。
4. 用 `avdmanager` 删除新创建的测试 AVD，并确认磁盘上的产物已经去掉。
