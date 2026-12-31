# PC 面板界面复核

以下截图来自 Chromium 加载的面板生产构建。测试使用模拟的 Tauri 接口和串流数据，数值仅用于检查布局。文件名末尾为窗口宽度，单位为 CSS 像素。

| 连接阶段 | 设置 |
| --- | --- |
| [等待头显 · 英文](en-listening-1024.png) | [视频 · 日文](ja-video-640.png) |
| [串流中 · 简体中文](zh-streaming-1024.png) | [输入 · 韩文](ko-input-640.png) |
| [重新连接 · 韩文](ko-reconnecting-640.png) | |
| [连接错误 · 日文](ja-error-640.png) | |

在已安装依赖的 `pc/panel` 目录运行以下命令可生成全套截图。请按本机环境设置 Chromium 路径。

```sh
npm run build
CHROMIUM=/usr/bin/chromium SCREENSHOTS=/tmp/panel-review node tests/locales.mjs
```
