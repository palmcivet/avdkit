# 组合计划

创建、编辑、重命名或迁移、克隆 AVD 都是由工具调用和文件事务组成的组合操作。公开 `Plan` 负责展示与审批；`core` 在执行前验证计划结构没有被篡改，再从计划保留的领域意图执行私有步骤。工具参数、临时路径和备份位置不进入公共契约。

## 计划类型与编译

```rust
let plan = kit.plan_create(draft)?;
let mut operation = kit.execute_plan(plan);
```

当前支持四类组合计划：

- `create_device`（`plan_create`）：默认优先通过 `avdmanager` 直接按目标 ID 与自定义路径（`-p`）创建设备，未安装或未就绪时回退到 Android CLI 从预设档位生成临时设备再重命名；随后统一规范化镜像、显示名与可选自定义硬件配置。默认硬件对应能力 `devices_plan_create`，携带自定义硬件时对应 `devices_plan_create_custom_hardware`。
- `edit_device`（`plan_edit`）：按需改写已有 AVD 的显示名、硬件配置与默认启动方式（`quick` 或 `cold`），对应能力 `devices_plan_edit`。至少需要指定一项变更。
- `move_device`（`plan_move`）：重命名 AVD ID、迁移 `.avd` 存储目录，或同时完成两者，对应能力 `devices_plan_move`。目标目录必须是规范化的绝对路径，且不能与源目录互相包含。
- `duplicate_device`（`plan_duplicate`）：复制已有 AVD 的索引与数据目录，清理克隆体中的运行时锁文件和旧快照，再改写 `AvdId`、显示名与内部路径，对应能力 `devices_plan_duplicate`。

所有 `plan_*` 编译入口都是纯计算，不依赖平台和已安装工具；没有安装工具时仍可生成计划供审阅。编译期校验参数合法性：例如非零的硬件数值、非空且不含首尾空白与控制字符的 `display_name`、合法的迁移路径。`execute_plan` 才检查对应能力与动态前提。

## 自包含计划与自定义步骤

每份计划包含稳定 ID、计划类型、有序步骤、补偿说明和 `PlanIntent`。意图保留完整的领域草稿，因此计划序列化、跨出口审批后仍可执行，不依赖进程内注册表。

调用方可以通过 `Plan::with_custom_step(id, description)` 在内置步骤末尾追加 `caller_custom` 步骤，用于写入业务侧配置或执行后置钩子：

- 自定义步骤必须位于内置步骤之后，步骤 ID 非空且在整份计划内唯一，且不能声明自动补偿（`compensation` 必须为空）。
- 包含 `caller_custom` 步骤的计划必须通过 `execute_plan_with_custom_steps` 提供步骤执行器；直接调用 `execute_plan` 返回 `precondition_failed`。
- 自定义步骤失败时，先前已完成的内置文件事务或新建产物会一并进入自动回滚与补偿。

`execute_plan` 与 `execute_plan_with_custom_steps` 会重新编译意图，并核对决定执行行为的结构：计划 ID、类型、内置步骤数量与顺序、步骤 ID、步骤类型以及补偿位置。结构被改写时返回 `invalid_input`；步骤描述只用于展示，不参与比较，库调整措辞后已保存的计划仍可执行。计划合法性先于能力检查。

## 预检与并发锁

执行固定使用 `Kit` 持有的环境快照与 `Policy` 进行预检：

- 所有组合计划包含文件改写步骤，要求 `policy.file_operations` 为 `true`。
- `create_device` 默认优先选择 `avdmanager`，备选 `android_cli`（可通过 `KitConfig.tool_preference` 覆盖）：
  - **`avdmanager` 路径**：检查 `avdmanager`（及 Java 17+）、`emulator`、`adb` 与相关 SDK 工具包可用，直接调用 `avdmanager create avd -n <id> -k <image> -d <profile> -p <avd_root>/<id>.avd`。该路径原生支持独立的 `ANDROID_AVD_HOME`，且不会创建或占用 `<profile>` 同名的临时 AVD，预检与加锁只检查目标 `<id>`。
  - **`android_cli` 备选路径**：检查 `android`、`emulator`、`adb` 可用，要求 AVD 根目录位于 `ANDROID_USER_HOME/avd`，并同时校验目标 `<id>` 与临时档位 `<profile>` 均无冲突。
  - 若目标系统镜像尚未安装：
    - `policy.implicit_install` 为 `false`（默认）时，预检返回 `package_not_found`，并在 `Error.reasons` 中附带指向 `packages_install` 的 `LibraryOperation` 补救建议；
    - `policy.implicit_install` 为 `true` 时，预检先确认存在可用的包安装工具（`android_cli` 或 `sdkmanager`，不受 `policy.explicit_install` 限制）并按 `policy.license_acceptance` 检查 SDK 许可协议，随后在 `create` 步骤内自动下载并安装缺失镜像，并在操作结束后刷新 `Kit` 缓存的 SDK 状态。
- `edit_device`、`move_device`、`duplicate_device` 基于 `avd_files` 实现，要求 `adb` 可用以便确认涉及的源或目标 AVD 均未在运行，并在写入前核对源文件完整性及目标名称、目标目录不冲突。

运行判断与 `running()` 共用同一套发现逻辑，见[运行时](runtime.md)。`avdmanager` 与 Android CLI 的实测差异见 [cmdline-tools 实测行为](../development/findings/cmdline-tools.md) 与 [Android CLI 环境与调用行为](../development/findings/android-cli-environment.md)。

同一进程先在对应的 `avd_root` 作用域下按涉及的全部 AVD ID（`avdmanager` 创建只含目标 ID，`android_cli` 创建含档位 ID 与目标 ID，迁移与克隆含源和目标 ID，排序去重后）取得进程内写锁，避免死锁与并发写冲突，同时允许同一进程内管理不同 `avd_root` 的多个 `Kit` 实例互不阻塞。随后在 AVD 根目录以原子 `create_new` 建立目录锁文件 `.<产品名>-<key>.lock`。锁文件记录持有者 PID；遇到已存在的锁时，只有能确认该 PID 已退出才回收重试，否则返回 `precondition_failed`。

## 文件事务与校验

改写已有配置或索引前，执行器先把原始文件复制到操作备份目录（默认为 `<data_root>/backups/<operation_id>`，可通过 `KitConfig.backup_dir` 覆盖为 `<backup_dir>/<operation_id>`）。INI 修改只替换或移除目标键，保留未知行、原有顺序和值中额外的 `=`。

- `HardwareConfig` 支持覆盖内存、CPU 核数、屏幕宽高与像素密度、初始朝向、数据分区大小、SD 卡大小（`0` 表示禁用 SD 卡并移除 `sdcard.size`）、VM 堆大小、GPU 模式与设备外框。
- 创建计划改写系统镜像，或编辑计划修改了硬件配置并最终提交事务时，会自动清理 `snapshots/default_boot`、`read-snapshot.txt` 与 `snapshot.trace`，使旧的快速启动快照失效；若编辑计划中途失败并回滚，原有快速启动快照保持不变。
- 迁移与克隆除了更新索引的 `path` / `path.rel` 和 `config.ini` 的 `AvdId`，还会同步改写指向源目录内部的 `sdcard.path`、`data.path`、`skin.path`。目录复制保留符号链接，克隆跳过快照与 `.lock` 等运行时产物并在文件间响应取消。
- 文件更新统一采用同目录临时文件写入、`sync_all` 后原子重命名。跨文件系统迁移在完整复制后才拆除源目录，并在提交事务前通过 `AvdStore` 重新读取设备核对结果；收尾校验与提交全部成功后才发出最后一步的 `StepFinished` 事件。

删除设备时，`delete_device` 同样优先使用 `avdmanager`（`delete avd -n <id>`，支持独立 `ANDROID_AVD_HOME`），备选 Android CLI（`emulator remove --force <id>`）；若该 AVD 曾迁往自定义目录，命令完成后还会确认并清理迁出的自定义 `.avd` 目录。

## 持久计划日志与崩溃恢复

计划进入执行后，会在库数据目录 `plans/<operation_id>.json` 以原子替换方式维护持久计划日志（`IncompletePlan`），记录操作 ID、持有进程 PID、计划意图、已完成的步骤列表以及本次操作实际使用的 `backup_root`（`avdmanager` 直接创建无需临时档位备份，`backup_root` 为空；`android_cli` 临时档位创建、编辑与迁移记录对应的备份目录）。计划正常完成或执行完进程内回滚补偿后，该日志立即删除。

如果进程因崩溃或强制终止未能完成收尾，下次构造 `Kit` 或调用 `refresh()` 时，环境探测会扫描 `plans/` 目录：凡是持有者 PID 已退出的日志都会进入 `snapshot.incomplete_plans`，并附带 `incomplete_plan` 环境诊断。

调用方可通过 `kit.recover_incomplete_plans()` 执行恢复操作：

- 恢复操作与常规写计划一样获取恢复锁、进程写锁与目标 AVD 目录锁，并通过 `adb` 确认涉及的设备未在运行。
- 对中断的 `create_device`（`avdmanager` 路径仅清理目标 `<id>`，不会误删同名的已有档位 AVD；`android_cli` 路径同时清理目标 `<id>`、临时档位 `<profile>` 与备份）和 `duplicate_device` 清理半成品目录与索引；对中断的 `edit_device` 和 `move_device` 从操作备份还原原始配置、目录位置与索引文件，随后移除已恢复的日志条目并返回 `PlansRecovered`。

## 事件、取消与补偿

`Operation` 为每个正向步骤发送 `StepStarted` 和 `StepFinished`，并把工具 stdout、stderr 转换为 `Log`。取消令牌贯穿计划执行器、文件拷贝、驱动与进程组；任何步骤失败或取消后，执行器发送 `CompensationStarted`、`CompensationFinished`，回滚文件改动并清理备份。

最终 `Error.failed_step` 保留原始失败步骤，`Error.compensations` 单独记录每项补偿是否成功及其消息。补偿失败不会覆盖原始错误码。
