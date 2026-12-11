# SDK 包

已安装包来自本机 SDK 目录扫描。可安装包、安装、删除和更新默认先用 `android`，不可用时改用 `sdkmanager`。顺序可以用 `tool_preference` 调整。类型是 `Package`、`PackageId`、`PackageFilter` 和 `OperationResult`。

## 包标识

`PackageId` 把包路径拆成字段，而不是一条不透明字符串。

- `kind`：`system_image`、`platform`、`build_tools`、`emulator`、`platform_tools`、`command_line_tools` 或 `other`。
- `api`：API 级别。系统镜像省略 `android-` 前缀，例如 `"36"`。
- `tag`：系统镜像标签，例如 `google_apis`。
- `abi`：系统镜像的客户机架构，例如 `arm64-v8a`。
- `qualifier`：其余路径后缀。

`PackageId::parse` 接受分号写法和斜杠写法。

```text
system-images;android-36;google_apis;arm64-v8a
system-images/android-36/google_apis/arm64-v8a
```

构造和反序列化都会检查合法性。空段、`.`、`..`、反斜杠、通配符，以及缺少必填段的系统镜像或平台包，库都拒绝。

## 查询

```rust
let installed = kit.list_installed().await?;
let available = kit.list_available(PackageFilter {
    kind: Some(PackageKind::SystemImage),
    api: Some("36".into()),
    tag: Some("google_apis_playstore".into()),
    ..PackageFilter::default()
}).await?;
```

`packages_list_installed` 的实现是 `installed_sdk_files`。它直接返回快照里的包，不调用外部工具。

`packages_list_available` 默认用 `android sdk list --all`。备选是 `sdkmanager --list`。解析的是可安装包那一段。

`PackageFilter` 默认只保留当前主机 ABI 的系统镜像。例如 Apple Silicon 上默认只要 `arm64-v8a`。`all_abis: true` 或显式写出 `abi` 时，返回对应架构。`api` 写不写 `android-` 前缀都可以。

## 安装、删除和更新

这三项是长任务，返回 `Operation`。

```rust
let image = PackageId::parse("system-images/android-36/google_apis/arm64-v8a")?;
let mut operation = kit.install(image);
while let Some(event) = operation.next_event().await {
    println!("{event:?}");
}
let result = operation.result().await?;
```

`update(None)` 更新全部已安装包。`update(Some(id))` 只更新这一个。执行前会确认它已经装在本地。未安装时直接返回 `package_not_found`，不会把它当成一次新安装。成功后的结果是 `OperationResult::PackagesUpdated`。

`install`、`remove` 和 `update` 成功后，库会重扫 SDK 目录，并更新缓存里的已安装包和能力。只有库外面的进程改了 SDK 或环境变量时，才需要再调用 `refresh()`。

显式包操作要求 `explicit_install` 为 `true`（默认如此）。关掉之后，对应能力为 `unavailable`。直接调用得到 `capability_unavailable`。

## 许可

`android sdk install` 和 `android sdk update` 会自己把许可哈希写入 `<sdk>/licenses/`，不提示确认。`sdkmanager` 在许可未接受、且 stdin 已关闭时，会跳过安装，退出码仍可能是 0。库对两种工具使用同一套许可策略，见 [策略与配置](policy.md)。

`LicenseAcceptance::Never`（默认）在启动工具之前检查标准哈希。未接受时返回 `precondition_failed`，并给出补救，不启动下载。若某个包还依赖别的许可，工具输出了跳过安装的提示，同样映射为 `precondition_failed`。

`LicenseAcceptance::Allow` 会先写入标准哈希。调用 `sdkmanager` 时，还会从 stdin 送入确认，用来盖住预览版一类的附加许可。

## 进度和结果

包操作会发出事件：

- 工具按换行或 `\r` 刷出的文字变成 `Event::Log`。
- 还不知道总大小时，`Event::Progress` 的 `ratio` 为 `None`。
- 下载或解压能算出比例时，`ratio` 是 `0.0` 到 `1.0`，并且不会变小。
- 取消或超时会停掉整个工具进程组。用 `android` 安装时，还会删除没下完的 `.part` 文件。

命令返回之后，库再看磁盘：

- `install` 结束时，`<sdk>/<package>` 必须已经存在。否则返回 `internal`。
- `remove` 结束时，包目录必须已经不在。库会顺手删除它上面、且仍在 SDK 根目录之内的空目录。
