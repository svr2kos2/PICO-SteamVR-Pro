# PICO SteamVR Pro 头显端

主 APK 使用 `dev.svr2k.psvrp.headset`，面向 Android 15（API 35）的 PICO arm64 设备。连接页和离线自检使用 Kotlin 原生控件。串流在独立的 OpenXR Activity 中运行。头显接收双路 H.264（AVC）或 H.265（HEVC）视频，完成 AADT 逆映射，通过一个双眼投影层提交给 OpenXR。支持头部位姿、眼动、电脑声音播放和头显麦克风采集。手部输入尚未接入。

## 连接与退出

1. 在电脑端设置画面、音频输出设备、音频输入设备和麦克风处理模式，保存后启用串流。
2. 在头显点击“发现电脑”或手动输入局域网 IPv4。核对电脑地址与端口（默认 `9944`）。如需发送麦克风声音，勾选「允许本次串流向这台电脑发送麦克风声音」，然后点击「开始串流」。
3. 首次连接时，头显会请求眼动权限。已授权时，应用沿用系统授权，在 OpenXR 会话获得焦点且有有效眼动时向电脑发送注视方向。拒绝、取消或 45 秒内未作决定均可继续串流。未授权时，下次连接可能再次提示。设备不支持眼动、应用失焦或样本无效时，视线也会标为无效。此时若使用注视点编码，高清区固定在中心。
4. 头显获取双眼视锥，电脑确认投影后开始接收头部位姿。SteamVR 冷启动时，客户端最多等待 65 秒接收第一帧。可从系统菜单退出。投影开始后，若头显休眠使 OpenXR 进入 STOPPING，应用结束此次连接。唤醒后请手动连接。旋转重投影由 OpenXR 处理。码率设置保存后需在电脑上重启串流服务再连接。

仅在可信局域网使用。发现功能通过 UDP 广播 `PSVRP_DISCOVER_1` 获取候选地址，由用户确认后才连接。当前开发协议不验证对端身份。视频、头部位姿、双眼视锥和获准发送的注视方向通过明文 TCP 传输，请勿将服务开放到公网。

头显授权眼动后，电脑会自动通过 OpenVR 向 SteamVR 应用提供有效视线。若需与其他本机应用联动，可在电脑端「设置」中开启「共享输入数据」，允许同一 Windows 登录会话中的应用通过[共享内存](../docs/inputs.md)读取头姿、瞳距和有效视线。关闭此开关不影响 OpenVR 眼动输出。如需撤回眼动授权，请在头显系统设置中管理本应用的权限。

## 音频

- 「音频输出」将电脑选定播放设备的声音送到头显。「音频输入」将头显麦克风送到电脑上的虚拟录音设备。原始采集、语音通话、语音识别和普通麦克风四种处理模式都在电脑端设置，对应 Android 的 `UNPROCESSED`、`VOICE_COMMUNICATION`、`VOICE_RECOGNITION` 和 `MIC`。实际处理由设备音频系统决定。
- 仅当电脑请求输入、用户明确允许本次连接录音且系统授予录音权限时，才会启动 `AudioRecord`。录音许可与眼动授权独立。连接页的勾选只对当前目标的一次连接有效，直接从 ADB 启动不会开启真实麦克风。拒绝录音依然可以播放电脑声音。应用暂停、OpenXR 失焦或断线时停止采集，原连接重新获得焦点后可恢复。
- 头显发送首个 POS1 后，音频单独连接同一电脑的临时 TCP 端口。PSA1 使用通过明文视频连接收到的临时密钥。请仅在可信局域网使用。每包 10 毫秒，48 kHz PCM16，立体声播放、单声道录音。音频异常不会结束视频串流。
- 调试 APK 可在启动 `StreamActivity` 时附加 `--ez probe true --ez syntheticMic true --ez noEyePrompt true`。此模式不录音，电脑启用音频输入后每 100 毫秒发送一次双极性测试脉冲。可用 `adb logcat -s PVS-Audio:I` 查看协商模式及 PCM 块计数。发布 APK 不包含合成信号。

**本地自检** 无需连接电脑。它从内置合成样例读取配置、视锥回执和单帧画面，核对位姿封包，再通过 MediaCodec 显示左蓝右橙的测试帧。此测试仅覆盖平面预览。真实头追、双眼显示和时延需要佩戴检查。

## 从源码构建

需要 JDK 21、Gradle 8.13、Android SDK Platform 35、Build Tools 35.0.0、NDK 28.2.13676358、SDK CMake 3.22.1。将 `JAVA_HOME`、`GRADLE_HOME`、`ANDROID_HOME` 分别指向安装目录。Windows 构建脚本也会查找 Android Studio 的 JDK、默认 SDK 和已有的 Gradle 8.13 二进制分发缓存。

从仓库根目录执行。首次构建需联网获取 Gradle 依赖和下表中的 SDK。依赖齐全后可加 `-Offline`。

```powershell
.\android\build.ps1
.\android\build.ps1 -Offline -Release
```

CMake 使用以下两个固定版本的官方归档。文件按下表文件名保存在本地 `android/.xr-sdk/` 中，不进入版本控制。离线环境可预先准备这些文件。SHA-256 见 [CMakeLists.txt](CMakeLists.txt)。每次配置原生构建时都会核验后再提取。

| 文件 | 构建用途 |
| --- | --- |
| [openxr_loader_for_android-1.1.53.aar](https://repo.maven.apache.org/maven2/org/khronos/openxr/openxr_loader_for_android/1.1.53/openxr_loader_for_android-1.1.53.aar) | 只提取 Khronos OpenXR C 头文件 |
| [pico-3.0.0.zip](https://sdk.picovr.com/developer-platform/sdk/PICO%20OpenXR%20SDK%203.0.0-20250422.zip) | 从 PICO OpenXR SDK 3.0.0 提取 arm64 的 `libopenxr_loader.so` |

调试包为 `android/build/outputs/apk/debug/psvrp-headset-debug.apk`，使用本机 Android 调试签名。发布构建生成 `android/build/outputs/apk/release/psvrp-headset-release-unsigned.apk`，需另行签名。两个变体都包含 PICO 加载器、当前项目编译的 `libpsvrp_headset.so` 和四份[合成样本](../protocol/fixtures/)。公开分发前需核对 PICO 加载器的再分发条款和声明。

也可直接执行 Gradle。以下命令清理并测试两个变体，无需头显、SteamVR、Python 或音频设备。

```sh
gradle -p android clean testDebugUnitTest assembleDebug testReleaseUnitTest assembleRelease
```

## 数据与显示

### 单层 AADT 与双眼配对

正式应用与测试包共用 [VID4](../protocol/README.md) 视频流程。构建时可用 `-LegendPlus` 生成独立测试包 `dev.svr2k.psvrp.legend`，方便在同一台设备保留测试配置。

- 头显先查找 HEVC 解码器。查到时发送 4 字节 `PSP5`，否则发送 `PSP4`。旧主机在回复首字节前关闭连接时，按 PSP5、PSP4、PSP3 顺序降级。收到部分回复、超时或明确停止时不降级。
- 电脑返回 PVS9、VID4 和 AUD1。PVS9 宽高表示**单眼**画布。VID4 标志为 1 时使用默认 AVC，为 3 时使用 HEVC Main 8 位。只有 PSP5 支持双路 HEVC。检测到解码器仍需在设备上验证所选尺寸和帧率下两路同时解码的能力。
- VID4 指定从流畅到传奇+ 的八档单眼参考网格，范围为 1728² 至 5184²。每档均支持带透明度的长画布和开发用方形画布。客户端按参考网格核对采样密度及画布，随后请求眼动权限。
- 流畅至超清四档的有效彩色区边长为参考边长的 1/2，外围相对密度为 60%。超高清至传奇+ 四档分别为 5/12 和 40%。头显按档位校验 FRM9 的注视坐标，Vulkan 用相应网格和曲线展开左右眼。超清与超高清的方形画布均为 1344²，展开尺寸和曲线由 VID4 区分。
- 每帧携带左右眼独立的 Annex B 访问单元。两路 MediaCodec 按协商格式解码，分别输出到各自的 AImageReader。只接收时间戳相同的完整眼对。渲染时由该时间戳取回源姿态、视锥、双眼注视中心和透明度。OpenXR 使用当前档位参考尺寸的双眼数组交换链，要求运行时和 Vulkan 支持此尺寸。
- 头显将 FRM9 的 0–256 整帧不透明度线性映射到 0–1。若 RG8 辅助面的 R 通道包含非全白像素，按左右并排的 AADT 坐标采样每眼 960 × 888 蒙版。采样限制在当前眼内。否则长画布使用有效彩色区下方的灰度透明度带，带高为彩色区边长的 1/3 向上取整，方形画布沿用整帧不透明度。两者都在线性空间预乘，再交给 OpenXR。保留透明度不会自动开启系统透视。
- 实时接收线程完整校验 zlib 数据后，只在下一帧压缩字节完全相同时复用展开结果。可变蒙版按帧保留 R8 快照，避免后续网络帧覆盖正在显示的蒙版。正常不透明内容无需逐帧复制蒙版或读取 GPU 数据。

### 串流中切换画质和编码格式

- 新版头显在初次交换视锥时发送 `XRD0`，支持外围 VRS 时发送 `XRD1`，电脑统一回复 `XRF2`。PSP5 在交换中断后重试一次相同能力。若 PSP4 旧主机在交换时断开，客户端会按能力依次尝试 `XRV1` 和 `XRF2`，不支持 VRS 时直接尝试 `XRF2`。这两种旧握手仅允许固定档位。
- 切换档位或编码格式时，电脑在完整的视频帧之间发出 `CFG1` 和新的 PVS9、VID4。头显校验配置，停止两路旧解码器。在 OpenXR 帧间释放旧图像和交换链，创建双眼交换链和两路解码表面，清空旧时间戳对应的元数据。相同尺寸切换格式也会重建解码器。此时可能短暂看不到视频画面。Activity、OpenXR 会话、参考空间、TCP 连接和音频保持不变，无需再次授权。
- 两路解码器都启动后，头显发送 `RDY1` 和 4 字节大端参考边长。下一帧两眼都必须包含 SPS、PPS 和 IDR，HEVC 还需包含 VPS，且 IDR 类型为 19 或 20。POS1 和 FRM9 序号保持递增。单独调整编码质量或码率由电脑编码器处理，无需重建头显资源。

### 会话与追踪

- VID4 初始化时检查 Vulkan 逐图元着色率和 2×2 支持。协商成功后，新版 PC 在所有档位的每帧都设置 FRM9 位 4，为双眼启用外围 VRS。高清区相交网格仍按各眼焦点逐像素着色。日志 `VID4 VRS supported` 表示可用能力，`VID4 VRS enabled` 表示实际使用的策略。VRS 管线创建失败时回退到全精度管线。

- 系统唤醒时，若配置已协商完成但发送视锥前连接意外中断，客户端在原地址按已协商的版本重试一次，保留动态切档能力。重试按新连接的 AUD1 更新端口与密钥。新连接的 PVS9、视频布局和眼动请求标志必须与首次协商完全相同。重试复用当前权限决定和头显视锥，不重复申请授权。收到 END1、用户退出、配置改变或完成 XRF2 后的断线均不自动重连。
- OpenXR 使用 `VIEW` 空间定位左右眼，将 LRUD 切线、平移与四元数作为 XRF2 发送。绘制始终以电脑回执为准。XRF2 保留 40–90 mm 范围内的实际眼位。若眼间距超出 POS1 支持的 45–85 mm，仅把 POS1 的瞳距字段限制到最近端点。首个头部样本发出前读取 PICO 的 `LOCAL_FLOOR`，不可用时尝试 `STAGE`，仅将地面的 Y 坐标用于调整 `LOCAL` 原点。读取失败则保留原始 `LOCAL` 并记日志。头部位姿与双眼投影共用同一空间，默认预测 50 ms，POS1 保留实际采样的单调时间。地面调整后重新连接即可使用新高度。
- 与当前电脑端连接时，每条 POS1 后附带 28 字节 EYE1，与对应的头部样本共享单调时钟。Android 仅在授予 `com.picovr.permission.EYE_TRACKING` 后启用 `XR_EXT_eye_gaze_interaction`。有效样本携带与头姿同空间的注视方向四元数。优先将 `XrEyeGazeSampleTimeEXT` 的实际测量时间转换为单调时钟，与当次 POS1 相差超过 150 ms 时丢弃该眼动样本。运行时未提供可用时间时，采用此次观察的头显单调时间。无效样本发送零时间戳与单位四元数。`gazeTimed` 统计带测量时间的样本，`gazeValid` 统计通过方向和时间检查的样本。日志不记录具体视线。连接未请求眼动的旧版电脑端时，头显省略 EYE1。
- 独立写线程发送最近的头部样本。网络读取和硬件解码不阻塞 OpenXR 显示循环。每帧核对 FRM9 头、长度上限、辅助平面与 Annex B 视频。当前不使用辅助面进行景深推断。
- MediaCodec 输出至 AImageReader。Vulkan 导入 AHardwareBuffer，并以实际图像时间戳查找对应的 FRM9 位姿、焦区与布局。丢帧时直接弃置无人使用的旧元数据。

### 旧版 HEVC 连接

以下仅适用于旧版电脑端的 VID1–VID3。旧版 PVS9 给出双眼并排 HEVC 图像的实际宽高。

- VID1 和 VID2 的单眼渲染尺寸范围为 960–7680 × 888–7104，两轴均为 8 的倍数。均匀模式下两种采样密度均为 1000‰。注视点模式支持内区 750–1000‰、外区 250–670‰，每个千分位整数均可用。
- 实际解码尺寸由 PVS9 指定。VID1 和 VID2 每轴先将电脑渲染尺寸乘以 `(内区千分数 + 3 × 外区千分数) / 4000`，按最接近的 8 像素取整，再分别限制单眼宽度不超过 3840、高度不超过 3552。双眼水平拼接后进入 MediaCodec 和 AImageReader。例如每眼渲染 7680 × 7104、内外密度 750‰ 和 250‰ 时，编码后的两眼合计 5760 × 2664。均匀模式在相同渲染尺寸下编码为 7680 × 3552。具体可用尺寸及帧率取决于头显的 HEVC 解码能力。
- FRM9 的 `flags & 2` 表示均匀布局，沿用单个双眼 Projection。注视点模式下，头显从同一张解码纹理直接绘制全视场底层和独立高清层。两层各用一个双眼数组交换链，共用一次 Vulkan 提交和一次 `xrEndFrame`。底层始终包含完整画面，高清层以预乘 Alpha 在源图 3.5% 宽的边缘过渡。运行时层数不足或拒绝第二层时退回单层。
- 双眼注视点编码只接受 PSP4 的 [VID3](../protocol/README.md) 固定布局，双眼视频为 4448 × 2056，不能通过视频尺寸推断布局。两层均用同一解包函数，广角层为 2592 × 2400，高清层为 1592 × 1472，高清层视野缩小至每轴切线范围的约 16.58%。支持的图层数量或交换链尺寸不足时会记录警告，并用单层解包。
- VID1 注视点编码的高清区每轴占原始眼图的 1/4。每眼原点来自当前解码时间戳对应的 FRM9，使用 3840 × 3552 参考网格。将高清区四角按旋转逆映射到提交给 OpenXR 的视锥，计算每眼独立的偏轴投影。复用旧视频帧时保留旧帧的源姿态、高清区域和旋转模式。两眼中任一高清区投影无效时，该帧仅提交底层。
- 仅 PSP4 可以设置 FRM9 的 `flags & 8`。默认由客户端将源图旋转到当前视角，按当前眼姿提交。置位时着色器取消这次旋转，底层使用源视锥，底层和高清层均按源头姿与眼部校准合成的方向提交给 OpenXR。两种模式均按当前眼位提交，头显不再按固定 6 米平面平移采样。位置追踪与电脑端立体渲染照常工作。首帧及切换时，`PVS` 日志输出 `XR draw rotation=client` 或 `XR draw rotation=openxr`，并记录图层数和 `translation=off`。
- 交换链尺寸在连接时确定，受每眼 3840 × 3552、OpenXR 和 Vulkan 上限约束。对于 VID1 和 VID2，设单轴实际编码像素为 E，平均采样密度为 D = 0.25 × 中心密度 + 0.75 × 外围密度。底层覆盖 E × 外围密度 / D，在可用渲染尺寸内至少取推荐尺寸。高清层按 E × 中心密度 / (4 × D) 留 25% 重投影余量，至少保留原单层对应的 1/4 轴长。两层使用相同的解码裁切和半纹素保护。交换链余量本身不会增加视频源细节。
- B3110 的 Pico XRRuntime 2.2.0 实测会把 `XrEyeGazeSampleTimeEXT.time` 固定填为 2。此时采用本次观测时间，故 `gazeTimed` 可为 0 且 `gazeValid` 持续增长。有效测量时间仍经过 150 ms 时差检查。

- 广角层和高清层优先使用 8 位 sRGB 交换链。着色器把解码颜色还原为线性光，在线性空间预乘透明度，Vulkan 写入时只对 RGB 做 sRGB 编码。查看 `XR Vulkan eye` 日志可确认格式，43 为 RGBA sRGB，50 为 BGRA sRGB。运行时不支持时回退到线性 UNORM8（37 或 44），此路径会损失暗部色阶。

## 受控实机测试

应用内启动和拥有 `android.permission.DUMP` 的调试 shell 可显式进入串流 Activity。仅在已获授权的测试设备上使用。下方 IP 为演示值。

```powershell
adb shell am start -W -n dev.svr2k.psvrp.headset/.StreamActivity --es host 192.168.1.2 --ei port 9944 --ei seconds 20
adb logcat -s PVS
```

`seconds` 从首帧提交后开始计时，省略时保持会话。`predictionMs` 可选范围为 0 至 100。观察日志中的 `PVS9`、`XR VID4 single projection`、`XR ready`、`PVS9 XRF2 accepted`、`POS1 started`、`FRM9` 和 `FIRST`。其中 `FIRST` 表示首个视频投影已提交给 OpenXR。后续的 `fresh` 和 `reuse` 分别计数新视频帧与重复投影。实际佩戴画面仍需核对。

调试包可加 `--ez noEyePrompt true` 验证固定中心模式。即使已有权限，本次也跳过申请和眼动采集，不改变系统授权。连接当前电脑端后，日志应出现 `Eye input enabled=false forceCenter=true`，`gazeValid` 累计计数保持为 0。此参数在发布包中无效。

调试包同时传入 `--ez probe true --ez noEyePrompt true --ez focusSweep true` 可模拟 6 秒周期的四向扫视与丢失跟踪。它从上行 EYE1 开始走 PC 编码和 FRM9 回传，不读取眼动。真实眼动测试仅传 `--ez probe true`。日志中 `dual` 为成功提交两层的帧数，`focusChanges`、`offAxis` 和 `centered` 分别统计左眼高清区原点变化次数、完全离轴帧数和居中帧数。可用 `./android/src/test/cpp/test.ps1` 离线复测几何映射与交换链尺寸。

**仅调试包可用的眼图检查**。在上述启动命令末尾加 `--ez probe true`，用明亮的左右眼分色图或四象限色块检查。首帧和之后每 90 帧，程序从左右眼 Vulkan 输出的 5 × 5 个位置分别抽取 8 × 8 像素。读回复用渲染队列原有的完成信号，只在 `EYE_PROBE` 日志输出汇总值。若运行时拒绝读回，程序会尝试用正常交换链继续。

- `eye=L/R` 对应左右眼。`TL`、`TR`、`BL`、`BR` 是横纵 25%、75% 交点附近的平均 RRGGBB，坐标从左上角起算。`center` 为正中央。
- 统计使用交换链原始码值，`encoding=sRGB` 或 `encoding=linear` 标明编码。只在相同编码下比较数值。`meanY` 是 RGB 加权均值，`peak` 是任一通道最大值，`lit` 统计 1,600 个像素中峰值大于 4 的数量。这些数值反映提交给 OpenXR 前的画面，不能代表最终镜片亮度。调试默认关闭，发布构建不编译此读回代码。

### 双眼注视点编码的取帧与逐帧时序对照

VID4 和 90 Hz 下，调试包可以在应用私有目录创建一次性标记 `files/xr-timing.once`，或从 ADB 启动时附加 `--ei compareLayers 1`。日志写入 `files/decode.csv` 和 `files/pick.csv`。VID4 始终使用同一双眼投影层，不轮换下文中的旧版图层配置。普通连接不生成逐帧记录。

### 旧版 VID3 时序实验

调试包与发布包在 VID3 且 90 Hz 时均默认按到达时间取图。VID1 和 VID2 沿用取最新帧策略。

以下对照仅适用于调试包、VID3 且 90 Hz。连接前在应用私有目录创建一个标记，随后正常连接并打开测试图。每个标记只使用一次，计时从第一张视频投影开始，测完自动恢复默认策略。不要同时创建两个标记。

| 标记 | 预热 | 对照顺序 |
| --- | --- | --- |
| `files/xr-timing.once` | 12 秒 | 每段 16 秒，原版、共用截止时间、按元数据顺取、共用截止时间、按元数据顺取、原版 |
| `files/xr-pairs.once` | 10 秒 | 每段 7 秒，原版、候选、候选、原版、候选、原版、原版、候选 |

也可以直接启动上述串流 Activity，附加 `--ez comparePairWindow true --ei seconds 139`，不需要创建标记。预热 12 秒后，每段 10 秒，双帧保留条件按 5、2、2、5、2、5、5、2、5、2、2、5 ms 切换。第 132 秒恢复默认条件，取帧记录持续到第 134 秒。两个条件共用同一组预取图像、相同的旧图年龄上限和等待预算。

单独测 OpenXR 图层时使用 `--ei compareLayers 1 --ei seconds 139`，第二轮将 1 换成 2 以反向运行。需要 VID3、90 Hz、调试包、双投影支持且关闭眼图回读。**空图层期间没有视频画面**。从首张视频投影起预热 12 秒，随后按 2、0、4、1、5、3、1、3、5、0、2、4 每段 10 秒切换，第 132 秒恢复正常双层。全程使用默认取帧策略，所有宽视野尺寸在会话开始时创建，切换不重建解码器。

| `profile` | 宽视野交换链各边相对原尺寸 | 细节层 |
| --- | --- | --- |
| 0 | 无，仍解码取图并提交零层 | 无 |
| 1 | 100% | 无 |
| 2 | 100% | 原尺寸 |
| 3 | 50% | 无 |
| 4 | 50% | 原尺寸 |
| 5 | 75% | 原尺寸 |

仅此对照在 `pick.csv` 末尾增加 `waitStart,waitEnd,profile,gpuTag,gpuNs,shouldRender`。前两项包围 `xrWaitFrame`，`begin` 在 `xrBeginFrame` 返回后记录。Vulkan 命令缓冲的首尾时间戳在复用现有栅栏时读取，按 `gpuTag` 关联原行的 `start`，`gpuNs=0` 表示无测量。不要把 GPU 时间与提交至预计显示的时间相加。排除每段开头的切换期，空图层只能比较调度和取图，不计算画面更新率或显示延迟。`display` 是 OpenXR 的预计显示时刻，实际亮屏时刻需另测。

取最新帧策略在收到后续数据且解码尚未完成时最多补等 3 ms。共用截止时间的策略让图像通知和同步栅栏共用一次预算。按元数据顺取时，队列中有一至两条记录就尝试 `acquireNext`，记录数不能证明图像仍然可取。

双眼注视点编码的默认策略在回调线程取得实际图像和栅栏，最多留两张。取帧时若较新一张取得不足 5 ms，较早一张取得不足 22 ms，则先用较早一张。其他情况直接取最新。只有收到完整后续帧且没有可取图像时才补等，最多 6 ms，并在预计显示前预留 1.5 个刷新周期和 0.75 ms 的 CPU 时间。图像在栅栏就绪后才交给 Vulkan。

下列命令使用 PowerShell 7.4 及以上。先执行第一行，在头显完成对照并断开后再执行最后两行。若连接多个设备，为每条命令加同一 `-s` 设备参数。

```powershell
adb shell run-as dev.svr2k.psvrp.headset touch files/xr-pairs.once
adb exec-out run-as dev.svr2k.psvrp.headset cat files/pick.csv > pick.csv
adb exec-out run-as dev.svr2k.psvrp.headset cat files/decode.csv > decode.csv
```

两张表都使用头显单调时钟。通过 `pts`（微秒）关联解码输出和取到的图像。其余时间戳为纳秒，`pcUs`、`encodeUs` 是电脑端耗时（微秒）。`output` 表示拿到解码输出，`before` 和 `after` 包围 `releaseOutputBuffer` 调用。返回时间只能近似估计图像何时可取。`pick.csv` 中 `start` 在等待上次 GPU 工作完成之后，`picked` 在取帧返回时，`submitted` 在 `xrEndFrame` 返回后，`display` 是预计显示时刻。用有焦点且有图层的 `fresh` 计数除以经过时间，剔除预热、每段首秒和 `block=-1`。计数反映应用提交的新图像，无法直接测出头显实际出光时间。两张表分别最多保存 15000 行，下一次对照会覆盖同名文件。

## 跨语言联调

下列示例在同一台电脑的三个终端中运行，工作目录均为仓库根目录。先构建，再分别启动两项服务。等两者输出 `LISTEN` 后，在第三个终端运行 JVM 联调。监听器完成预期连接后自动退出。

```powershell
cargo build --locked -p psvrp-core
cargo build --locked -p psvrp-protocol --example check_psa1

# 终端 1
.\target\debug\psvrp-core.exe probe --port 37695
# 终端 2
.\target\debug\examples\check_psa1.exe 37696
# 终端 3
.\android\build.ps1 -Offline -ProbeOnly -ProbePort 37695 -AudioProbePort 37696
```

如已构建 Windows 原生探针，可在终端 1 的命令末尾追加 `--native .\target\native\Release\pvr1-probe.exe`，让测试帧经过 C++ 与 Rust 共享内存。省略其中一个端口参数可单独验证另一个协议。

离线样例和 JVM 视频联调保留原来的单帧探针流程，省略版本前缀、VID1/VID2、AUD1 和 EYE1。常规单元测试单独覆盖新握手、不同编码尺寸、中心回退和眼动封包。视频联调核对 PVS9、XRF2、POS1、FRM9 的字段、解压后的辅助面和 HEVC 字节。音频联调用三条独立回环连接依次验证仅播放、仅麦克风和双向模式。PSA1 使用标准 JCE 接口。每次协商生成随机数，每个方向维护自己的分包计数。每包 10 毫秒的 48 kHz PCM16 静音样本，音频输出为 1920 字节立体声，音频输入为 960 字节单声道。关闭的方向仅传带认证的空心跳。测试共享向量只在 JVM 测试源码和 Rust 测试程序中使用。

## 来源与依赖

- 协议与原生渲染参考实验仓提交 `61db09d` 的 `streaming/client/`。眼动绑定与活动状态检查参考 `cpp/tracking.hpp`。从 `cpp/renderer.cpp`、头文件和 `shaders/stream.*` 提取 Vulkan 设备、交换链、解码图像导入和重投影逻辑，删去透视、桌面扩展、计数器与探针路径。重新组织 OpenXR 会话、Kotlin 网络接收与 PTS 关联。构建不读取实验仓文件。
- [合成协议样本](../protocol/fixtures/)来自仓库内的[生成脚本](../protocol/generate.ps1)。构建直接读取已有样本，无需安装视频编码工具。
- Android Gradle Plugin 8.13.2 与 Kotlin 2.1.20 版本固定。JUnit 4.13.2 仅用于本地测试。仓库中不包含私有签名、用户设备身份或录音。
