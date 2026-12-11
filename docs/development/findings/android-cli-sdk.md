# Android CLI SDK 包管理行为

实测与 bundle 分析环境：macOS arm64，Android CLI `1.0.15985488` / `1.0.16457483`。

## 列表

- `android sdk` 提供公开子命令 `list`、`install`、`update`、`remove`、`status`，以及若干隐藏子命令（`fetch`、`resolve`、`materialize`、`download`、`write-licenses`、`write-xml` 等）。
- `android sdk list --all` 按顺序输出 `Installed packages:` 与 `Available packages:` 两个区块。无匹配项时输出 `(no installed packages)` 或 `(no available packages)`；存在多个历史版本时在版本号后附带 `(+N)`；已安装包有可用更新时在版本列后输出 `-> <新版本>`。
- `android sdk list` 支持 `*` 通配符，包路径以 `/` 分隔；API 名称存在小数、扩展与预览变体（如 `36.1`、`37.0`、`-ext18`、`CANARY`）。实测 `--all` 耗时约 3 秒（对比 `sdkmanager --list` 需 1–2 分钟）。

## 安装与更新

### 许可

- `android sdk install <pkg>` 与 `android sdk update [<pkg>]` 在完成解压与提交后，内部直接调用 `WriteLicenses.write()`，对所用许可文本计算 SHA-1 并以追加创建方式写入 `<sdk>/licenses/<license-name>`，全程无交互提示。

### 进度

- 非 TTY 下执行 `android sdk install` 时，stdout 仅输出单行 `\r<下载 URL>...`，不输出百分比进度。实测下载并安装 `system-images/android-35/google_apis/arm64-v8a` 耗时 3 分 37 秒，占用 3.8 GB。

### `package.xml`

- `android sdk install` 会改写已安装组件的 `package.xml`（实测涉及 `emulator`、`platform-tools`、`platforms/android-36`）。

## 本地仓库

### 索引

- `android sdk` 将仓库索引与包清单保存在 `<sdk>/.sdk/objects/`（`SdkLocalProto$Object` 二进制 protobuf 格式），引用保存在 `<sdk>/.sdk/refs/head` 与 `<sdk>/.sdk/refs/remote`。
- `materialize` 阶段生成的 `Sdk` protobuf 对象在每个 `SdkEntry` 中记录包路径、版本、下载 URL、归档字节大小（field 4，varint）和 40 字符十六进制归档 SHA-1（field 5）。

### 下载文件

- 下载阶段先写入 `<sdk>/.sdk/arch/<archive-sha1>.part`，下载完成后校验 SHA-1 并通过 `ATOMIC_MOVE` 移动为 `<sdk>/.sdk/arch/<archive-sha1>`。

## 删除

- `android sdk remove` 在目标包不存在时退出码仍为 `0`，stdout 输出 `Package <pkg> not found.` 或 `None of the specified packages were found.`。
- `android sdk remove` 耗时约 2.5 秒，只删除包目录自身的文件，不会清理父级空目录（例如移除 `system-images/android-35/google_apis/arm64-v8a` 后会残留空的 `system-images/android-35/google_apis/`）。

## `source.properties`

- 本地 `source.properties`：`emulator` 包含 `Pkg.Path`，实测版本的 `platform-tools`（`37.0.1`）与系统镜像（`android-36/google_apis_playstore/arm64-v8a`）不包含 `Pkg.Path`；三者均包含 `Pkg.Revision`。
