# 组合计划

创建、编辑、重命名或迁移、克隆，都是工具调用加上文件事务。公开的 `Plan` 用来显示和审批。执行前，库检查计划结构仍和编译结果一致，再按计划里的意图做。工具参数、临时路径和备份位置不在公共契约里。

## 怎么用

```rust
let plan = kit.plan_create(draft)?;
let mut operation = kit.execute_plan(plan);
```

`plan_*` 只做计算。没装工具也可以编译出计划供审阅。编译时检查参数，例如硬件数值非零、`display_name` 非空且没有首尾空白或控制字符、迁移路径合法。`execute_plan` 才检查能力和当时的前提。

每份计划有稳定 ID、类型、有序步骤、补偿说明和 `PlanIntent`。意图里留着完整草稿，所以计划序列化、拿到别处审批之后仍能执行。不依赖进程里的登记表。

`execute_plan` 会按意图重新编译，并检查决定行为的结构。结构包括计划 ID、类型、内置步骤的数量和顺序、步骤 ID、步骤类型，以及补偿在哪一步。结构和编译结果不一致时，返回 `invalid_input`。步骤描述只给人看，不参与比较。库改了措辞之后，已经保存的计划仍能执行。计划是否合法，先于能力检查。

## 四类计划

- `create_device`（`plan_create`）：默认用 `avdmanager`，按目标 ID 和 `-p` 指向的目录直接创建。不可用时，用 Android CLI 从预设档位创建临时设备，再改名。然后统一写入镜像、显示名和可选硬件。默认硬件对应 `devices_plan_create`。带自定义硬件时对应 `devices_plan_create_custom_hardware`。
- `edit_device`（`plan_edit`）：按需改写显示名、硬件和默认启动方式（`quick` 或 `cold`）。对应 `devices_plan_edit`。至少要指定一项。
- `move_device`（`plan_move`）：重命名、迁移 `.avd` 目录，或两件一起做。对应 `devices_plan_move`。目标目录必须是规范化的绝对路径，且不能和源目录互相包含。
- `duplicate_device`（`plan_duplicate`）：复制索引和数据目录，清掉克隆体里的锁文件和旧快照，再改写 ID、显示名和内部路径。对应 `devices_plan_duplicate`。

## 自定义步骤

用 `Plan::with_custom_step(id, description)` 在内置步骤后面追加 `caller_custom`。可以用来写你自己的配置。

- 自定义步骤必须排在内置步骤之后。
- 步骤 ID 非空，且在整份计划里唯一。
- `compensation` 必须为空。库不替这一步自动补偿。
- 含有这种步骤的计划必须交给 `execute_plan_with_custom_steps`。直接 `execute_plan` 返回 `precondition_failed`。
- 自定义步骤失败时，前面已经完成的文件事务和这次创建的设备会一起回滚。

## 执行前会拒绝什么

执行使用 `Kit` 持有的快照和 `Policy`。

- 这些计划都要改文件，所以 `file_operations` 必须为 `true`。
- 创建默认先选 `avdmanager`，再选 `android_cli`。`tool_preference` 可以改这个顺序。
- `avdmanager` 路径需要 `avdmanager`、Java 17 或更高、`emulator` 和 `adb`。它遵守单独的 `ANDROID_AVD_HOME`，也不会占用和档位同名的设备。预检和锁只看目标 ID。
- `android_cli` 路径需要 `android`、`emulator` 和 `adb`。AVD 根目录必须在 `ANDROID_USER_HOME/avd`。目标 ID 和临时档位都不能冲突。
- 系统镜像还没安装时：`implicit_install` 为 `false`（默认）则返回 `package_not_found`，并建议走 `packages_install`。为 `true` 时，在 `create` 步骤里安装镜像。这不受 `explicit_install` 限制。许可仍按 `license_acceptance` 检查。结束后刷新缓存的 SDK 状态。
- 编辑、迁移和克隆要求 `adb` 可用，用来确认涉及的设备都没有启动。写入前还检查源文件，以及目标名称、目标目录不冲突。

是否已启动，和 `running()` 用同一套发现逻辑。见 [运行时](runtime.md)。两种工具的差异见 [cmdline-tools 实测行为](../development/findings/cmdline-tools.md) 和 [Android CLI 环境与调用行为](../development/findings/android-cli-environment.md)。

同一进程里，库按涉及的 AVD ID 加写锁，避免并发写。`avdmanager` 创建只锁目标 ID。`android_cli` 创建同时锁档位 ID 和目标 ID。迁移和克隆锁源和目标。不同 AVD 根目录上的多个 `Kit` 不会互相挡住。磁盘上的锁记下持有进程。只有能确认该进程已经退出，才会回收并重试。否则返回 `precondition_failed`。

改已有文件之前，库把原文件复制到备份目录。默认是 `<data_root>/backups/<operation_id>`，可用 `backup_dir` 覆盖。INI 只替换或删除目标键，保留未知行、原有顺序，以及值里多出来的 `=`。

创建时改了系统镜像，或编辑提交了硬件变更，库会清掉 `snapshots/default_boot`，让旧的快速启动快照失效。编辑中途失败并回滚时，原来的快速启动快照保持不动。迁移和克隆还会改写指向源目录内部的 `sdcard.path`、`data.path`、`skin.path`。复制保留符号链接。克隆跳过快照和 `.lock` 一类启动后留下的文件，并在文件之间响应取消。

`delete_device` 优先用 `avdmanager delete avd`，备选 `android emulator remove --force`。设备曾经迁到自定义目录时，命令结束后还会确认并清掉那个目录。

## 中断之后

执行开始后，库在数据目录 `plans/<operation_id>.json` 写下未完成计划。里面有操作 ID、持有进程、意图、已完成的步骤，以及这次的 `backup_root`。`avdmanager` 直接创建时，`backup_root` 为空。计划正常完成，或本进程里的补偿做完之后，库删除这个文件。

进程崩溃，或外面的信号停掉它时，下次 `Kit::new` 或 `refresh()` 会扫描 `plans/`。持有进程已经不在的日志进入 `snapshot.incomplete_plans`，并带 `incomplete_plan` 诊断。

`recover_incomplete_plans()` 做恢复：

- 它同样加锁，并用 `adb` 确认涉及的设备没有启动。
- 中断的创建和克隆：清掉半成品目录和索引。`avdmanager` 路径只清目标 ID，不会误删同名的已有档位设备。`android_cli` 路径同时清目标 ID、临时档位和备份。
- 中断的编辑和迁移：从备份还原配置、目录和索引。
- 然后去掉已恢复的日志，返回 `PlansRecovered`。

`Operation` 为每个正向步骤发送 `StepStarted` 和 `StepFinished`，并把工具输出转成 `Log`。任一步失败或取消后，发送 `CompensationStarted` 和 `CompensationFinished`，回滚文件改动并清掉备份。

最终 `Error.failed_step` 保留原来的失败步骤。`Error.compensations` 单独记录每项补偿是否成功。补偿失败不会盖住原来的错误码。
