# PICO SteamVR Pro 头显端

主 APK 使用 `dev.svr2k.psvrp.headset`，面向 Android 15（API 35）的 PICO arm64 设备。连接页和离线自检使用 Kotlin 原生控件。串流在独立的 OpenXR Activity 中运行，接收 HEVC 视频并发送头部位姿。无论使用哪种视频采样模式，电脑每次连接都会请求注视方向。支持电脑声音播放和头显麦克风采集。手部输入尚未接入。

## 连接与退出

1. 在电脑端设置画面、音频输出设备、音频输入设备和麦克风处理模式，保存后启用串流。
2. 在头显点击“发现电脑”或手动输入局域网 IPv4。核对电脑地址与端口（默认 `9944`）。如需发送麦克风声音，勾选「允许本次串流向这台电脑发送麦克风声音」，然后点击「开始串流」。
3. 首次连接时，头显会请求眼动权限。已授权时，应用沿用系统授权，在 OpenXR 会话获得焦点且有有效眼动时向电脑发送注视方向。拒绝、取消或 45 秒内未作决定均可继续串流。未授权时，下次连接可能再次提示。设备不支持眼动、应用失焦或样本无效时，视线也会标为无效。此时若使用注视点编码，高清区固定在中心。
4. 头显获取双眼视锥，电脑确认投影后开始接收头部位姿。SteamVR 冷启动时，客户端最多等待 65 秒接收第一帧。可从系统菜单退出。投影开始后，若头显休眠使 OpenXR 进入 STOPPING，应用结束此次连接。唤醒后请手动连接。切换画面设置后，在电脑上重启串流服务再连接。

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

- 头显先发送 4 字节 `PSP3`，再读取电脑的 PVS9、VID1 或 VID2，以及 AUD1。PVS9 给出双眼并排 HEVC 图像的实际宽高。VID1 和 VID2 指定单眼渲染宽高及内外采样密度。当前电脑端使用注视点编码时通过 VID1 请求眼动，使用均匀编码时通过 VID2 的输入标志位 0 请求眼动。此版本的 APK 需要支持 PSP3 的电脑端。客户端核验编码尺寸与布局，检查眼动权限，随后创建 OpenXR 会话。等待系统权限时，前台和网络分别处理，电脑中止会话后客户端会返回。
- 系统唤醒时，若配置已协商完成但首次 XRF2 回执前连接意外中断，客户端仅在原地址重试一次 PSP3。重试按新连接的 AUD1 更新端口与密钥。新连接的 PVS9、视频布局和眼动请求标志必须与首次协商完全相同。重试复用当前权限决定和头显视锥，不重复申请授权。收到 END1、用户退出、配置改变或完成 XRF2 后的断线均不自动重连。
- OpenXR 使用 `VIEW` 空间定位左右眼，将 LRUD 切线、平移与四元数作为 XRF2 发送。绘制始终以电脑回执为准。XRF2 保留 40–90 mm 范围内的实际眼位。若眼间距超出 POS1 支持的 45–85 mm，仅把 POS1 的瞳距字段限制到最近端点。首个头部样本发出前读取 PICO 的 `LOCAL_FLOOR`，不可用时尝试 `STAGE`，仅将地面的 Y 坐标用于调整 `LOCAL` 原点。读取失败则保留原始 `LOCAL` 并记日志。头部位姿与双眼投影共用同一空间，默认预测 50 ms，POS1 保留实际采样的单调时间。地面调整后重新连接即可使用新高度。
- 与当前电脑端连接时，每条 POS1 后附带 28 字节 EYE1，与对应的头部样本共享单调时钟。Android 仅在授予 `com.picovr.permission.EYE_TRACKING` 后启用 `XR_EXT_eye_gaze_interaction`。有效样本携带与头姿同空间的注视方向四元数。优先将 `XrEyeGazeSampleTimeEXT` 的实际测量时间转换为单调时钟，与当次 POS1 相差超过 150 ms 时丢弃该眼动样本。运行时未提供可用时间时，采用此次观察的头显单调时间。无效样本发送零时间戳与单位四元数。`gazeTimed` 统计带测量时间的样本，`gazeValid` 统计通过方向和时间检查的样本。日志不记录具体视线。连接未请求眼动的旧版电脑端时，头显省略 EYE1。
- 独立写线程发送最近的头部样本。网络读取和硬件解码不阻塞 OpenXR 显示循环。每帧核对 FRM9 头、长度上限、辅助平面与 Annex B 视频。当前不使用辅助面进行遮挡或景深推断。
- MediaCodec 输出至 AImageReader。Vulkan 导入 AHardwareBuffer，并以实际图像时间戳查找对应的 FRM9 位姿、焦区与布局。丢帧时直接弃置无人使用的旧元数据。
- VID1 和 VID2 的单眼渲染尺寸范围为 960–7680 × 888–7104，两轴均为 8 的倍数。均匀模式下两种采样密度均为 1000‰。注视点模式支持内区 750–1000‰、外区 250–670‰，每个千分位整数均可用。
- 实际解码尺寸由 PVS9 指定。每轴先将电脑渲染尺寸乘以 `(内区千分数 + 3 × 外区千分数) / 4000`，按最接近的 8 像素取整，再分别限制单眼宽度不超过 3840、高度不超过 3552。双眼水平拼接后进入 MediaCodec 和 AImageReader。例如每眼渲染 7680 × 7104、内外密度 750‰ 和 250‰ 时，编码后的两眼合计 5760 × 2664。均匀模式在相同渲染尺寸下编码为 7680 × 3552。具体可用尺寸及帧率取决于头显的 HEVC 解码能力。
- FRM9 的 `flags & 2` 表示均匀布局，沿用单个双眼 Projection。注视点模式下，头显从同一张解码纹理直接绘制全视场底层和独立高清层。两层各用一个双眼数组交换链，共用一次 Vulkan 提交和一次 `xrEndFrame`。底层始终包含完整画面，高清层以预乘 Alpha 在源图 3.5% 宽的边缘过渡。运行时层数不足或拒绝第二层时退回单层。
- 高清区每轴占原始眼图的 1/4。每眼原点来自当前解码时间戳对应的 FRM9，使用 3840 × 3552 参考网格。根据当前眼位和 6 米平面的位移近似，将源图四角逆映射到当前视锥，计算每眼独立的偏轴投影。复用旧视频帧时更新显示姿态，保留旧帧的高清区域。两眼中任一高清区投影无效时，该帧仅提交底层。
- 交换链尺寸在连接时确定，受每眼 3840 × 3552、OpenXR 和 Vulkan 上限约束。设单轴实际编码像素为 E，平均采样密度为 D = 0.25 × 中心密度 + 0.75 × 外围密度。底层覆盖 E × 外围密度 / D，在可用渲染尺寸内至少取推荐尺寸。高清层按 E × 中心密度 / (4 × D) 留 25% 重投影余量，至少保留原单层对应的 1/4 轴长。两层使用相同的解码裁切和半纹素保护。交换链余量本身不会增加视频源细节。
- B3110 的 Pico XRRuntime 2.2.0 实测会把 `XrEyeGazeSampleTimeEXT.time` 固定填为 2。此时采用本次观测时间，故 `gazeTimed` 可为 0 且 `gazeValid` 持续增长。有效测量时间仍经过 150 ms 时差检查。

## 受控实机测试

应用内启动和拥有 `android.permission.DUMP` 的调试 shell 可显式进入串流 Activity。仅在已获授权的测试设备上使用。下方 IP 为演示值。

```powershell
adb shell am start -W -n dev.svr2k.psvrp.headset/.StreamActivity --es host 192.168.1.2 --ei port 9944 --ei seconds 20
adb logcat -s PVS
```

`seconds` 从首帧提交后开始计时，省略时保持会话。`predictionMs` 可选范围为 0 至 100。日志依次包含 `PVS9` 和 `VID1` 或 `VID2` 协商结果、`XR ready`、`PVS9 XRF2 accepted`、`POS1 started`、`FRM9`、`FIRST`。其中 `FIRST` 表示首个视频投影已提交给 OpenXR。后续的 `fresh` 和 `reuse` 分别计数新视频帧与重复投影。实际佩戴画面仍需核对。

调试包可加 `--ez noEyePrompt true` 验证固定中心模式。即使已有权限，本次也跳过申请和眼动采集，不改变系统授权。连接当前电脑端后，日志应出现 `Eye input enabled=false forceCenter=true`，`gazeValid` 累计计数保持为 0。此参数在发布包中无效。

调试包同时传入 `--ez probe true --ez noEyePrompt true --ez focusSweep true` 可模拟 6 秒周期的四向扫视与丢失跟踪。它从上行 EYE1 开始走 PC 编码和 FRM9 回传，不读取眼动。真实眼动测试仅传 `--ez probe true`。日志中 `dual` 为成功提交两层的帧数，`focusChanges`、`offAxis` 和 `centered` 分别统计左眼高清区原点变化次数、完全离轴帧数和居中帧数。可用 `./android/src/test/cpp/test.ps1` 离线复测几何映射与交换链尺寸。

**仅调试包可用的眼图检查**。在上述启动命令末尾加 `--ez probe true`，用明亮的左右眼分色图或四象限色块检查。首帧和之后每 90 帧，程序从左右眼 Vulkan 输出的 5 × 5 个位置分别抽取 8 × 8 像素。读回复用渲染队列原有的完成信号，只在 `EYE_PROBE` 日志输出汇总值。若运行时拒绝读回，程序会尝试用正常交换链继续。

- `eye=L/R` 对应左右眼。`TL`、`TR`、`BL`、`BR` 是横纵 25%、75% 交点附近的平均线性 RRGGBB，坐标从左上角起算。`center` 为正中央。
- `meanY` 表示样本的平均线性亮度，`peak` 是任一通道最大值，`lit` 统计 1,600 个像素中峰值大于 4 的数量。这些数值反映提交给 OpenXR 前的画面，不能代表最终镜片亮度。调试默认关闭，发布构建不编译此读回代码。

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

离线样例和 JVM 视频联调保留原来的单帧探针流程，省略 PSP3、VID1/VID2、AUD1 和 EYE1。常规单元测试单独覆盖新握手、不同编码尺寸、中心回退和眼动封包。视频联调核对 PVS9、XRF2、POS1、FRM9 的字段、解压后的辅助面和 HEVC 字节。音频联调用三条独立回环连接依次验证仅播放、仅麦克风和双向模式。PSA1 使用标准 JCE 接口。每次协商生成随机数，每个方向维护自己的分包计数。每包 10 毫秒的 48 kHz PCM16 静音样本，音频输出为 1920 字节立体声，音频输入为 960 字节单声道。关闭的方向仅传带认证的空心跳。测试共享向量只在 JVM 测试源码和 Rust 测试程序中使用。

## 来源与依赖

- 协议与原生渲染参考实验仓提交 `61db09d` 的 `streaming/client/`。眼动绑定与活动状态检查参考 `cpp/tracking.hpp`。从 `cpp/renderer.cpp`、头文件和 `shaders/stream.*` 提取 Vulkan 设备、交换链、解码图像导入和重投影逻辑，删去透视、桌面扩展、计数器与探针路径。重新组织 OpenXR 会话、Kotlin 网络接收与 PTS 关联。构建不读取实验仓文件。
- [合成协议样本](../protocol/fixtures/)来自仓库内的[生成脚本](../protocol/generate.ps1)。构建直接读取已有样本，无需安装视频编码工具。
- Android Gradle Plugin 8.13.2 与 Kotlin 2.1.20 版本固定。JUnit 4.13.2 仅用于本地测试。仓库中不包含私有签名、用户设备身份或录音。
