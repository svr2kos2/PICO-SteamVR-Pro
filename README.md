# PICO SteamVR Pro

为 PICO 头显开发的 Windows 串流主机与 Android 客户端。目标是在原版 SteamVR 上提供视频、头手追踪和双向音频。PC 使用 Rust 与 C++，桌面面板使用 Tauri 2、Svelte 和 TypeScript，头显客户端使用 Kotlin。

**当前为串流开发预览。** 桌面版支持普通双眼渲染、[OpenXR 四视图](docs/streaming.md#openxr-四视图)、眼动 AADT 和双路 H.264 或 H.265 编码。头显按同一时间戳配对两眼视频，经 Vulkan 逆映射后提交一个 OpenXR 双眼投影层。旋转重投影交给运行时。支持头追、经授权的眼动与双手骨骼、可自定义的手势模块、SteamVR Input 与双向音频。Lighthouse 手柄自动融合为实验功能，AMD AMF 双路硬件编码已提供实验支持。

![桌面控制面板](docs/overview.png)

请同时更新桌面程序、核心、驱动和正式头显客户端。可直接从面板启动，无需独立的实验启动器或测试包。

## 启动桌面程序

保留 `dist` 内的 `PSVRP.exe`、`psvrp-core.exe` 和 `psvrp_pro\` 驱动目录。面板需要 Windows x64 和 WebView2。关闭面板窗口后托盘继续工作。再次打开主程序会显示已有实例的窗口。

1. 电脑需要已初始化的 SteamVR 和支持 NVENC API 13 的 NVIDIA 显卡，或支持 AMF 的 AMD 显卡及对应驱动。所选格式需支持双路并发编码，头显需支持对应的双路解码。先关闭已有 SteamVR。在头显安装[主程序和输入组件](android/README.md#从源码构建)。仅串流可只装主程序。
2. 电脑和头显接入同一可信局域网。打开 `PSVRP.exe` 即自动开始监听。「概览」可随时关闭或开启服务。若 Windows 提示联网，仅在可信专用网络允许核心通信。
3. 在头显打开 PICO SteamVR Pro，应用自动搜索局域网，点选可信电脑的 IP 即可连接。也可手动输入 IPv4 地址和端口 `9944`。拿到有效双眼视锥和头部位姿后，电脑自动启动 SteamVR，默认使用你的个人环境。
4. 面板显示「正在串流」后可启动 VR 场景。断线后面板显示「头显待机」，PSVRP 保留本次 SteamVR 会话，等待重连没有时限。两端更新后，串流中休眠，唤醒并回到原串流界面时会自动尝试恢复。头显 IP 可以改变，电脑 IP 和端口需保持不变。
5. 主动退出头显应用、单纯断网或使用旧版时，请在头显上重新点选电脑。手动接回同一会话需要沿用头显上次连接的 IP。若地址已变且无法自动恢复，先退出游戏和 SteamVR，等面板显示「等待头显连接」再连接。也可点「停止串流」关闭本次 SteamVR 和监听，需要时再点「开启服务」。详见[待机与重连](docs/streaming.md#待机与重连)。

**可以保留 PICO Connect。** PSVRP 仅在本次启动时跳过官方串流驱动，保留个人 SteamVR 设置、绑定和其他兼容的驱动。切换串流软件前请退出当前 SteamVR。要隔离配置，可在「设置」打开「使用私有 SteamVR 实例」，下次启动 SteamVR 时生效。详见[两种启动模式](docs/streaming.md#steamvr-环境)。

**仅在可信局域网开启服务。** 局域网设备可直接发起串流、启动 SteamVR 并接收画面。自动恢复使用临时标识查找原会话，服务不验证对方身份。发现使用 UDP，恢复标识、视频、头部位姿和已授权的眼动、面部、手部和旋钮数据经 TCP 明文传输。请勿开放到公网。无需注册系统驱动、改写 SteamVR 文件、安装 OpenHouse 或使用 ADB 转发。详见[联调与实测](docs/streaming.md)。

在[音频设置](docs/audio.png)选择设备和麦克风处理模式。**音频输出**默认使用 Windows 的默认播放设备，也可指定设备。连接的头显能听到该设备上所有应用的声音。**音频输入**默认关闭。开启后，点选电脑即可按系统权限使用麦克风。在 VRChat 等应用里选择同一虚拟麦克风。关闭的方向立即停止。首次开启麦克风或切换处理模式后，请在头显上重新点选电脑。见[音频说明](docs/streaming.md#音频)。

在「画面」拖动画质滑条，可在「流畅」到「传奇+」八档之间切换。选择档位会同时调整 SteamVR 单眼推荐尺寸、AADT 彩色区、编码画布和头显展开尺寸。游戏可以自行选择实际渲染尺寸。各档参数见[画面设置](docs/streaming.md#画面设置)。

「视频编码」自动优先使用 NVIDIA NVENC，也可指定 AMD AMF（实验）。选择厂商会同时选择合成和编码显卡，下次启动 SteamVR 生效。实际启用的编码器由驱动回报。[显卡选择及测试结果](docs/streaming.md#硬件编码器)。

编码格式可选 AVC（H.264）、HEVC（H.265）或 AV1。NVENC 的 HEVC 和 AV1 支持 [10-bit SDR](docs/streaming.md#画面设置)，两种编码在 3120 档及以下均可独立选择 8-bit 或 10-bit 的 4:4:4 打包。编码质量可独立选择 P1 速度优先、P3 均衡或 P5 质量优先。默认 AVC 和 P1。切换编码格式时头显可能短暂黑屏。仅调整编码质量时，头显继续使用原解码器。旧版头显沿用 AVC，面板保留 HEVC 偏好。

更新桌面版和头显 APK 后，串流中松开滑块即可应用，无需重启 SteamVR。切换画质时头显可能短暂黑屏，部分游戏要重新启动才会采用新的推荐尺寸。「目标码率」滑条独立调节双眼总码率（20–1000 Mbps），调整时不重建解码器。默认「传奇+」和 600 Mbps，升级和换档均保留原码率。支持外围 VRS 的头显在所有档位自动启用这项功能。

头显分别请求眼动和手部追踪权限，拒绝授权仍可串流。使用 [SteamVR Dashboard](docs/streaming.md#手追与-steamvr-dashboard) 时，左手伸出食指和中指，下滑打开菜单，上滑关闭。看向目标，任一只手用拇指和食指捏合即可切换激光并点击，捏住移动可拖动。拇指与中指捏住后，移动手掌即可连续滚动。关闭菜单后，双手可同时用中指捏合操作虚拟摇杆。VRChat 默认左手移动，右手转向。

**[面部追踪](docs/streaming.md#面部追踪)** 在 PC「输入 → 面部追踪」开启并选择「VRChat 直连 OSC」，在游戏内开启 OSC。头显直接连接可信电脑，首次使用时按系统提示授权。以后连接自动沿用 PC 开关。自动识别原生面捕与兼容的头像 `v2` 参数，无需安装 VRCFT。

**[透视](docs/streaming.md#头显透视与无障碍)** 在 PC「环境 → 透视」保存偏好，打开总开关后用旋钮或手势调节强度。普通透视和浮窗保护无需无障碍授权。手臂分割需要调整时，连接同一台头显的 ADB，电脑会按需临时配置，由头显应用确认。关闭总开关时电脑会通过 ADB 请求恢复原值，断开串流后头显也会自行恢复。

**[头显按键](docs/streaming.md#头显按键)** 在 PC「输入 → 头显按键」勾选「旋转控制」或「拦截旋钮按下」后，即可编辑对应动作。「接管返回主菜单」在同一卡片中独立控制旋钮弹窗和掌心菜单图标。串流时连接同一台 B3110 的 ADB，点「通过 ADB 开启」授权无障碍服务，并只将「PSVRP 头显输入」加入电池优化白名单，减少休眠后接管失效的情况。此设置可能增加待机耗电。接管旋钮按下或主菜单时，长按旋钮 3 秒可暂停本次接管。若已授权却持续未绑定，回到串流前台，按提示连接同一台头显后点「通过 ADB 重新绑定」。

**[手柄自动融合](docs/streaming.md#手柄自动融合)** 默认关闭。首次打开「输入 → 手柄自动融合」即可选择「自动识别」或用户电脑上的 Lighthouse 手柄预设。列表从当前用户的 SteamVR 安装目录生成。已配对且能判断左右手时，预设在下次启动 SteamVR 时直接生效，缺少注册信息时再由原驱动学习。使用个人 SteamVR 环境，建议先对齐两个空间。Dashboard 中拿起手柄会接管激光，放下当前手柄后同侧恢复视线瞄准。扣扳机或用裸手捏合食指即可换手并点击。游戏沿用手柄原有绑定，无需给 SteamVR 或 OpenHouse 安装补丁。其他型号的接入方式见[手柄融合适配指南](docs/controller-fusion.md)。

在「输入」查看各手势的实时输出、选择目标或导入[Wasm 手势模块](modules/gestures/README.md)。一个输出可同时送到 SteamVR、PSVRP 功能和其他模块。游戏和 Dashboard 的具体动作在 SteamVR Input 中改绑。

个人 SteamVR 环境启动时会尝试加载 Lighthouse 代理。使用 OpenHouse 时始终采用 [PSVRP 独立房间地图](docs/alignment.md#openhouse-独立房间)，沿用个人 SteamVR 设置。原版 Lighthouse 保留原地图。串流中可随时开关「环境 → [空间对齐](docs/alignment.md)」，关闭会撤销偏移，新版头显也会停止同步锚点。

开启空间对齐后，如果没有外部变换，程序会按可用锚点自动恢复校准。等电脑识别房间，至少一只实体手柄或 Tracker 定位有效后，**即使没有锚点或未授予空间数据权限，也可以手动校准**。

- [手动多点校准](docs/alignment.md#手动多点校准)时，把同一台设备依次放在至少三个分散且不共线的位置。每次对照透视画面调节 XYZ，确认重合后点「采样」。检查残差后点「应用拟合」，结果用于本次连接，校准面板自动退出。
- 检测到[外部变换](docs/alignment.md#外部偏移)时，程序暂停自动对齐和手动校准。可以直接把实测结果保存到锚点。

**重连、重新开启空间对齐或检测到定位参考重置后，程序会按锚点重新恢复。** 要保留当前对齐，请允许头显访问空间数据，等待至少一台基站的驱动位姿有效，再添加、绑定或更新锚点。保存前后都无需切换空间对齐开关。新版两端还会在串流中[同步 PICO 地面](docs/streaming.md#地面同步)，无需授予空间数据权限。

每台基站的位置和朝向直接保存在锚点坐标系中。重新连接时，一台共同基站即可恢复，有多台时[联合求解](docs/alignment.md#多基站联合求解)。包含有效基站记录的旧锚点也能使用，自动恢复不改写原档案。基站布局变化或锚点结果不一致时，程序会提醒用户并保持对齐。

**锚点、名称、校准和基站记录保存在头显上。** 电脑保留上次同步的[只读预览](docs/alignment.md#只读预览)，断开头显后仍可查看列表和详情，预览不会用于对齐或写回头显。空间对齐默认关闭。开启并授权后，电脑会收到本应用的全部锚点档案，包括其他房间的记录，还可修改或删除锚点。数据在局域网中明文传输，请仅点选可信电脑。

若需与本机应用联动，请在「设置」开启「共享输入数据」。此项默认关闭，切换立即生效。开启后，同一 Windows 会话的应用可通过[共享内存](docs/inputs.md)读取头姿、瞳距和已授权的合并视线、双手关节与捏合强度。关闭共享仍可使用 SteamVR 手追、眼动和注视点编码。如需禁用采集，请在头显的系统设置中撤销相应权限。

```powershell
.\dist\PSVRP.exe          # 打开面板
.\dist\PSVRP.exe --tray   # 仅启动托盘
.\dist\PSVRP.exe --panel-only-quit  # 开启核心独立运行后，仅退出面板和托盘
.\dist\PSVRP.exe --quit   # 完整退出，包括保留在后台的核心
```

默认情况下，面板进程结束时核心一起退出。开启「设置 → 核心独立运行」后，可从托盘选「仅退出控制面板」保留串流。再次打开同目录的主程序会接回原核心。「退出 PSVRP」始终完整退出。详见[桌面预览说明](packaging/README.md)。

## 在头显中预览锚点

头显连接页的「空间锚点」支持离线查看。串流时也可在桌面「环境 → 空间对齐」点选已定位锚点旁的「在头显中预览」。两端打开[同一个透视场景](docs/alignment.md#在头显中预览)，标出锚点和保存时的基站位置及朝向。按返回键，或先平视再低头看向地面约 1.5 秒退出。由桌面打开时，串流会暂停，退出后自动尝试接回原 SteamVR 会话。

## 从源码构建

在 Windows x64 上准备 PowerShell 7.4 或更新版、Rust stable MSVC、Visual Studio 2022 的 C++ x64 工作负载、Windows SDK、Vulkan 头文件（Vulkan SDK 或 Android NDK）、Node.js 24 和 npm。在仓库根目录执行以下命令。

```powershell
rustup target add wasm32-unknown-unknown
.\build.ps1
```

默认构建还需 CMake 3.21+。生成两个 EXE 和驱动目录，检查清单与二进制文件，暂不制作安装包。首次构建需下载依赖，之后可用 `-Offline`。重新构建前请从托盘退出，在运行中的文件不会被强制覆盖。

| 命令 | 用途 |
| --- | --- |
| `.\build.ps1 -Offline -DesktopOnly -Incremental` | 快速重建桌面程序，复用已安装的前端依赖 |
| `.\packaging\check.ps1` | 只读检查桌面产物并显示 SHA-256 |
| `.\build.ps1 -CoreOnly` | 运行 Rust、原生共享内存和模拟设备测试，需要 CMake 3.21+ |
| `.\build.ps1 -Full` | 完成桌面构建、核心与界面测试、Android 调试 APK、音视频协议联测 |
| `.\android\build.ps1` | 单独构建[头显客户端](android/README.md) |
| `.\native\build-driver.ps1 -TestGpu` | 运行真实 D3D11 和 NVENC 编码测试，不启动 SteamVR |
| `.\native\build-driver.ps1 -TestAmf` | 测试 AMD 硬编、双眼配对、实时调参和恢复，不启动 SteamVR |

`-Full` 还需要 JDK 21、Gradle 8.13、Android SDK 35、Build Tools 35.0.0、NDK 28.2.13676358 和 Android SDK CMake 3.22.1。主程序和输入组件的调试 APK 分别保留在 `android\build\outputs\apk\debug\` 和 `android\input\build\outputs\apk\debug\`。这些命令不安装应用，不启动 SteamVR，不需要头显或 Python。

## 组件

| 目录 | 职责 |
| --- | --- |
| [pc/core](pc/core) | Rust 核心、局域网发现与会话、SteamVR 隔离启动、帧队列和 Windows 音频端点 |
| [pc/panel](pc/panel) | Windows 入口、系统托盘与控制面板，见[音频设置](docs/audio.png) |
| [pc/channel](pc/channel) 与 [native](native) | PVR1 共享内存、OpenVR 头显驱动、D3D11 合成、NVENC 与 AMF |
| [pc/protocol](pc/protocol) 与 [protocol](protocol) | 视频、位姿、双向音频协议以及跨语言合成样本 |
| [android](android) | 主程序负责连接、头追、双路解码和 OpenXR 投影，独立输入组件负责旋钮和按键 |
| [modules](modules) | 内置功能边界、Wasm 手势与导入示例 |
| [packaging](packaging) | 桌面文件清单、产物更新与只读校验 |

## 提交规范

所有新提交均使用 Conventional Commits，标题格式为 `type(scope): description`，作用域可省略。例如 `feat(stream): support foveated video` 或 `fix(android): retry interrupted XR negotiation`。

## 验证范围

完整构建在回环地址分配临时端口，先用模拟位姿请求原生参考帧，再检查 Kotlin 接收到的 HEVC 和解压后的 RG8 平面。音频检查用三次独立连接覆盖音频输出、音频输入和双向模式，仅传输合成静音数据。测试不更改录音设备。详见[协议与复测](protocol/README.md)。

实机已使用 RTX 4080 SUPER 和 B3110 验证 SteamVR 测试场景到头显双眼纹理及 OpenXR 提交。佩戴观感、运动稳定性和游戏交互仍待验收。PSVRP Desk 和 PSVRP Live 单独维护，F2R 不在本项目范围内。

项目许可证与完整分发清单仍待确定。公开发布前须核对[来源和依赖](SOURCES.md)。
