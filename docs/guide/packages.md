# SDK 包

SDK 包管理分为两条路径：已安装包直接扫描本地 SDK 目录；远程可安装包查询、安装、移除和更新默认优先调用 Android CLI，不可用时自动回退到 `cmdline-tools` 的 `sdkmanager`（也可通过 `KitConfig.tool_preference` 调整顺序）。所有入口共享 `model` 中的 `Package`、`PackageId`、`PackageFilter` 与 `OperationResult`。

## 包标识

`PackageId` 将 SDK 包路径表示为结构化字段，而不是不透明字符串：

- `kind`：`system_image`、`platform`、`build_tools`、`emulator`、`platform_tools`、`command_line_tools` 或 `other`
- `api`：API 级别或平台版本（系统镜像省略 `android-` 前缀，例如 `"36"`）
- `tag`：系统镜像标签，例如 `"google_apis"`、`"google_apis_playstore"`
- `abi`：系统镜像客户机架构，例如 `"arm64-v8a"`、`"x86_64"`
- `qualifier`：其余路径后缀

`PackageId::parse` 同时接受仓库分号写法（`system-images;android-36;google_apis;arm64-v8a`）和 SDK 相对路径写法（`system-images/android-36/google_apis/arm64-v8a`）。构造与反序列化都会执行 `validate()`，拒绝空段、`.`、`..`、反斜杠、通配符以及缺少必填段的系统镜像或平台包。

## 已安装包与可安装包

```rust
use avdkit::{Kit, KitConfig, PackageFilter, PackageKind};

let kit = Kit::new_async(KitConfig::default()).await?;

let installed = kit.list_installed().await?;
let available = kit
    .list_available(PackageFilter {
        kind: Some(PackageKind::SystemImage),
        api: Some("36".into()),
        tag: Some("google_apis_playstore".into()),
        ..PackageFilter::default()
    })
    .await?;
```

`packages_list_installed` 的实现名为 `installed_sdk_files`，直接返回环境快照扫描到的包列表，不依赖外部工具。

`packages_list_available` 默认优先路由到 `android_cli`（调用 `android --sdk=<SDK> sdk list --all`），备选 `sdkmanager`（调用 `sdkmanager --sdk_root=<SDK> --list` 并注入 `ToolEnvironment.java_home`），解析远程 `Available packages:` / `Available Packages:` 区块。`PackageFilter` 默认将系统镜像限制为当前主机的 `host.android_abi`（例如 Apple Silicon 上只返回 `arm64-v8a`），避免返回本机无法原生运行的架构；设置 `all_abis: true` 或显式指定 `abi` 时返回对应架构。

## 安装、移除与更新

安装、移除和更新是长任务，返回可观察、可取消的 `Operation`：

```rust
use avdkit::PackageId;

let image = PackageId::parse("system-images/android-36/google_apis/arm64-v8a")?;
let operation = kit.install(image);

while let Some(event) = operation.next_event().await {
    println!("{event:?}");
}

let result = operation.result().await?;
kit.refresh().await?;
```

`update(None)` 更新全部已安装包，`update(Some(id))` 只更新指定包（执行前会校验该包已在本地安装，未安装时直接返回 `package_not_found`，避免 `sdkmanager --install <id>` 误把更新请求变成新装），完成后返回 `OperationResult::PackagesUpdated { package }`。`install`、`remove` 与 `update` 成功后会自动重扫本地 SDK 目录并刷新 `Kit` 缓存的已安装包与能力矩阵；仅当外部进程在库外修改了 SDK 或环境变量时才需要手动调用 `kit.refresh().await?`。

## 策略与许可检查

显式包管理操作要求 `policy.explicit_install` 为 `true`（默认值）；关闭时能力矩阵将 `packages_install`、`packages_remove`、`packages_update` 标记为 `unavailable`，直接调用返回 `capability_unavailable`（内部执行器同样拒绝并返回 `precondition_failed`）。

Android CLI 在执行 `sdk install` 或 `sdk update` 时会自动计算许可哈希并写入 `<sdk>/licenses/`，不会提示调用方确认；Java 版 `sdkmanager` 在许可未接受且非交互关闭 stdin 时则会跳过安装并仍以退出码 `0` 结束。库在两套工具之上提供统一的许可策略语义：

- `LicenseAcceptance::Never`（默认策略，不代调用方接受协议）：`install` 与 `update` 在启动工具之前先通过 `env::android_sdk_license_accepted` 检查 `<sdk>/licenses/android-sdk-license` 是否已包含标准哈希。未接受时操作直接以 `precondition_failed` 失败，并在 `Error.reasons` 中附带写入许可哈希或开启 `allow` 的 `Manual` 补救建议，不会启动底层下载进程；若某个特殊包依赖额外许可文件导致 `sdkmanager` 输出跳过安装提示，驱动同样拦截并映射为 `precondition_failed`。
- `LicenseAcceptance::Allow`：在获取 SDK 包目录锁后，若标准哈希尚未存在，先通过临时文件 + `sync_all` + 原子重命名写入 `<sdk>/licenses/android-sdk-license`；调用 `sdkmanager` 时同时通过非阻塞 stdin 传入许可确认输入以覆盖预览版等附加许可。

## 流式日志与安装进度

包操作通过 `process::Runner` 的流式接口运行：

- 子进程按换行或回车（`\r`）刷新的输出实时转换为 `Event::Log`
- 使用 `android_cli` 时，下载期间轮询 `<sdk>/.sdk/arch/*.part` 临时文件，并结合 `<sdk>/.sdk/objects/` 中记录的归档总字节数计算单调递增比例，发出 `Event::Progress { ratio: Some(0.0..=1.0) }`；总大小尚未落盘但检测到下载开始时发出 `Event::Progress { ratio: None }`
- 使用 `sdkmanager` 时，解析流式输出中的进度条：远端清单拉取与更新计算阶段（`Loading local repository`、`Fetch remote`、`Computing updates`）发出 `Event::Progress { ratio: None }`，实际包下载与解压阶段按百分比发出单调递增的 `Event::Progress { ratio: Some(0.0..=1.0) }`
- 取消或超时会终止整个工具进程组，并在使用 `android_cli` 时清理 `<sdk>/.sdk/arch/*.part` 残留文件

## 执行后校验与目录清理

Android CLI 与 `sdkmanager` 在部分失败场景下（例如卸载不存在的包或未接受许可跳过安装）仍返回退出码 0，且卸载嵌套包后会留下空的父目录。执行器在驱动错误分类与命令返回后补充两项保障：

- `install` 完成后校验 `<sdk>/<package>` 目录确实已在磁盘上生成，否则返回 `internal`
- `remove` 完成后从包目录向上递归删除 `<sdk>` 下的空父目录（不越过 `sdk_root`），并校验包目录已不存在
