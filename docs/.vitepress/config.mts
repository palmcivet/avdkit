import { defineConfig } from 'vitepress'

export default defineConfig({
  lang: 'zh-CN',
  title: 'avdkit',
  description: 'Android 虚拟设备生命周期管理库',
  cleanUrls: true,

  markdown: {
    config(md) {
      const defaultFence = md.renderer.rules.fence!
      md.renderer.rules.fence = (tokens, idx, options, env, self) => {
        const token = tokens[idx]
        if (token.info.trim() === 'mermaid') {
          return `<Mermaid code="${encodeURIComponent(token.content)}" />`
        }
        return defaultFence(tokens, idx, options, env, self)
      }
    },
  },

  themeConfig: {
    nav: [
      { text: '使用指南', link: '/guide/getting-started', activeMatch: '^/guide/' },
      { text: '契约参考', link: '/reference/capabilities', activeMatch: '^/reference/' },
      { text: '架构设计', link: '/explanation/architecture', activeMatch: '^/explanation/' },
      { text: '内部实现', link: '/internals/process', activeMatch: '^/internals/' },
      { text: '实测记录', link: '/findings/cmdline-tools', activeMatch: '^/findings/' },
    ],

    sidebar: {
      '/guide/': [
        {
          text: '使用指南',
          items: [
            { text: '快速开始', link: '/guide/getting-started' },
            { text: '核心概念', link: '/guide/concepts' },
            { text: '策略与配置', link: '/guide/policy' },
            { text: 'SDK 包', link: '/guide/packages' },
            { text: '设备与机型', link: '/guide/devices' },
            { text: '组合计划', link: '/guide/plans' },
            { text: '运行时', link: '/guide/runtime' },
            { text: 'Swift 绑定', link: '/guide/swift' },
          ],
        },
      ],
      '/reference/': [
        {
          text: '契约参考',
          items: [
            { text: '能力、原因与补救', link: '/reference/capabilities' },
            { text: 'JSON 数据契约', link: '/reference/json' },
            { text: '错误与 JSON', link: '/reference/errors' },
          ],
        },
      ],
      '/explanation/': [
        {
          text: '架构设计',
          items: [
            { text: '分层架构', link: '/explanation/architecture' },
            { text: '环境与路由', link: '/explanation/environment' },
          ],
        },
      ],
      '/internals/': [
        {
          text: '内部实现',
          items: [
            { text: '进程执行', link: '/internals/process' },
            { text: '工具驱动', link: '/internals/drivers' },
            { text: '测试', link: '/internals/testing' },
          ],
        },
      ],
      '/findings/': [
        {
          text: '实测记录',
          items: [
            { text: 'cmdline-tools', link: '/findings/cmdline-tools' },
            { text: 'Android CLI SDK 包管理', link: '/findings/android-cli-sdk' },
            { text: 'Android CLI 模拟器与 AVD', link: '/findings/android-cli-emulator' },
            { text: 'Android CLI 环境与调用', link: '/findings/android-cli-environment' },
            { text: 'UniFFI 与 Swift 6', link: '/findings/uniffi-swift' },
          ],
        },
      ],
    },

    search: {
      provider: 'local',
      options: {
        translations: {
          button: {
            buttonText: '搜索文档',
            buttonAriaLabel: '搜索文档',
          },
          modal: {
            noResultsText: '未找到相关结果',
            resetButtonTitle: '清除查询条件',
            footer: {
              selectText: '选择',
              navigateText: '切换',
              closeText: '关闭',
            },
          },
        },
      },
    },

    outline: {
      level: [2, 3],
      label: '本页目录',
    },

    docFooter: {
      prev: '上一页',
      next: '下一页',
    },

    returnToTopLabel: '回到顶部',
    sidebarMenuLabel: '菜单',
    darkModeSwitchLabel: '主题',
    lightModeSwitchTitle: '切换到浅色模式',
    darkModeSwitchTitle: '切换到深色模式',
  },
})
