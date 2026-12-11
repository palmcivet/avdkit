---
layout: home

hero:
  name: avdkit
  text: Android 虚拟设备生命周期管理库
  tagline: 把 Android 官方 CLI 工具封装成一套可查询、可回滚、可信赖的接口。
  image:
    src: /hero.svg
    alt: 笔记本屏幕里显示着一部手机，表示模拟器
  actions:
    - theme: brand
      text: 快速开始
      link: /guide/getting-started
    - theme: alt
      text: 核心概念
      link: /guide/concepts

features:
  - title: 统一路由官方工具
    details: 兼容 Android CLI（android）和 cmdline-tools（sdkmanager / avdmanager）。结合 emulator、adb 与 AVD 文件。按本机环境和偏好选择实现。
  - title: 看清本机能力与缺口
    details: capabilities() 列出各项能力当前是否可用。不可用则给出原因，同时建议下一步可以执行的命令或操作。
  - title: 计划与回滚
    details: 创建、编辑、迁移和克隆先编译成可序列化的 Plan。改写文件前自动备份，失败后执行补偿，进程异常中断后，可以按持久日志恢复。
  - title: 状态与取消
    details: 核对磁盘与进程的真实状态：退出码为 0 但操作失败时，仍返回失败；表格错位时，仍以磁盘和进程的状态为准。长任务返回 Operation，支持进度事件与进程组级取消清理。
  - title: 策略中立
    details: 是否隐式安装镜像、是否开放显式包管理、是否自动接受 SDK 许可、是否改写 AVD 文件，都由 Policy 决定。
  - title: Rust 与 Swift 共用模型
    details: Rust 和 Swift 6 共用可序列化的 model、稳定的错误码和三态 Field。Swift 的 Task 取消会传到进程组。
---
