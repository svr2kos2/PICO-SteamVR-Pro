# PC 面板界面复核

以下截图来自 Chromium 加载的面板生产构建。测试使用模拟的 Tauri 接口和串流数据，数值仅用于检查布局。文件名末尾为窗口宽度，单位为 CSS 像素。

| 连接阶段 | 设置 |
| --- | --- |
| [等待头显 · 英文](en-listening-1024.png) | [视频 · 日文](ja-video-640.png) |
| [串流中 · 简体中文](zh-streaming-1024.png) | [输入 · 韩文](ko-input-640.png) |
| [重新连接 · 韩文](ko-reconnecting-640.png) | [透视状态 · 英文](en-environment-640.png) |
| [连接错误 · 日文](ja-error-640.png) | [手势编辑失败 · 英文](en-edit-640.png) |
| [等待头显 · 英文窄窗](en-listening-640.png) | [核心离线 · 简体中文](zh-offline-640.png) |

[基站比对与超限提示 · 英文](en-comparison-640.png) · [手动校准采样 · 韩文](ko-manual-640.png)

每种语言覆盖 18 个画面。概览在 1024 × 700 和 640 × 480 两种窗口中检查，设置页允许垂直滚动。弹窗截图只截取可视区域。

键盘回归包括展开和复制完整错误、编辑绑定失败后查看原文、按 Esc 返回原控件，以及切换语言后保留当前页面和返回路径。另测回环地址不会作为可连接地址展示。

空间对齐用例覆盖冲突、长警告、基站偏差超限、缺少位姿和手动校准采样。检查折叠后仍有本地化操作或状态，展开后能看到完整诊断。

在已安装依赖的 `pc/panel` 目录运行以下命令可生成全套截图。请按本机环境设置 Chromium 路径。

```sh
npm run build
CHROMIUM=/usr/bin/chromium SCREENSHOTS=/tmp/panel-review node tests/locales.mjs
```
