# PICO SteamVR Pro 头显端

面向 **PICO Space Pro（Android 15 / API 35，arm64）**：

- **主应用** `moe.svr.psvrp.headset`：PICO Spatial UI 连接页 + 独立 OpenXR 串流 Activity。
- **可选输入组件** `moe.svr.psvrp.input`：无图标、无网络权限的独立无障碍服务，仅在需要接管旋钮和头显按键时安装（必须与主应用**同签名**）。

## 连接与权限要点

- 通过 UDP `9944` 广播发现电脑，TCP `9944` 连接；SteamVR 冷启动时首帧最多等待 65 秒，首帧提交后自动关闭连接页。
- **权限降级**：眼动拒绝/取消/超时（45 s）仍可串流（注视点高清区固定中心）；手追、面捕、录音、空间数据按需单独授权。
- 首页「工具与权限」右上角的**解码自检**可离线跑 MediaCodec 解码检查（左蓝右橙测试帧）。

### 休眠与唤醒

支持恢复协议且已提交首帧后，休眠唤醒回到原 `StreamActivity` 会自动接回原 SteamVR 会话（允许头显换 IP，电脑 IP/端口须不变；网络未就绪最多重试 5 轮）。以下情况需回连接页重新点选电脑：

- 主动退出应用、系统销毁串流 Activity、电脑返回 `END1`、重试耗尽。
- 休眠期间首次开启音频输入或更换麦克风处理模式。

## 空间锚点

首页「空间锚点」在授予空间数据权限后可离线查看并预览锚点（退出方式：点按钮、按返回键，或先平视再低头看地面约 1.5 秒）。电脑端也能发起预览（暂挂串流进入待机，退出后自动恢复）。

- 目录文件：`files/spatial-anchors-v1.bin`（`XAL1` + CRC32，上限 128 条）。
- 构建时默认读本机 SteamVR `resources/rendermodels/lh_basestation_valve_gen2` 生成基站模型，可用 `STEAMVR_PATH` 或 `-PsteamVrPath=...` 覆盖。
- 对齐与同步规则见[空间对齐](../docs/alignment.md)。

## 面部追踪

连接页主动点选电脑后自动协商 `XR_BD_facial_simulation` 默认模式（需 `com.picovr.permission.FACE_TRACKING` 与 `android.permission.RECORD_AUDIO`）。

- 电脑开启开关且 OpenXR 聚焦时创建追踪器；获准眼动时另在 VIEW 空间取合并视线（> 50 ms 丢弃）。
- 输出模式与校准见[面部追踪](../docs/streaming.md#面部追踪)。

## 音频

- 连接页点选电脑时发放一次性麦克风许可。电脑开启音频输入、录音权限有效、应用在前台且 OpenXR 首次聚焦后，允许启动 `AudioRecord`。弹出菜单或其他窗口时，只要串流仍可见且 Activity 保持 resumed，就继续回传。静音、暂停或 XR 不可见时停采。
- XR 仅可见时仍尝试提交全屏透视层并查询手部关节。显式捏合强度归零，电脑端仍可从骨骼识别手势。眼动和手臂分割仍要求聚焦。
- 独立 TCP 音频连接，48 kHz PCM16，10 ms 分包，立体声播放、单声道录音；处理模式由电脑设置（`UNPROCESSED`、`VOICE_COMMUNICATION`、`VOICE_RECOGNITION`、`MIC`）。

## 头显配置与按键

- 安装同签名 `moe.svr.psvrp.input` 后在电脑「输入 → 头显按键」通过 ADB 一键开启无障碍与电池优化白名单。主程序经签名权限本地 Binder 每 50 ms 续订，暂停、串流不可见、断开或 250 ms 未续订即释放。
- 串流仍在前台可见且持续收帧时，打开菜单或其他窗口仍回传四个实体键状态，并按原设置接管旋钮和实体键。只有 XR 和 Android 窗口都聚焦时才允许接管返回主菜单。
- **长按旋钮 3 秒**本地暂停接管（仅接管返回主菜单时同样有效）。
- 新版连接在外部文件目录写随机 16 B 十六进制 `psvrp-session-id`（签名匹配时同写 `psvrp-input-id`）供 ADB 核对设备身份，断开清理。
- 详情见[头显按键](../docs/streaming.md#头显按键)。

## 串流中的手势控制

Wasm 手势模块可绑定到以下头显端动作（仅当前连接有效）：

| 目标 | 效果 |
| --- | --- |
| 切换全屏透视 | 开关 `XR_FB_passthrough` 底层重建图层 |
| 透视不透明度 | 0（全虚拟）到 1（全透视） |
| 串流亮度 | 线性光空间调整双眼画面亮度 |
| 串流音量 | 调整当前播放轨音量 |
| 切换麦克风静音 | 静音停采，取消静音仍受授权、前台和可见性约束 |

### 手臂透视和浮窗

手臂透视依赖 `debug.pxr.seg.mask.canopenbyapp=0` 和 `debug.pxr.seg.mask.enable=1`，主 APK 通过 NDK 只读接口回报状态。PC 仅在总开关开启且会话标识匹配时通过 ADB 临时写入，并在关闭、断线或主 APK 退出时由头显临时 shell 恢复原值。详见[透视与手臂透视](../docs/streaming.md#透视与手臂透视)。

## 数据与显示

- 主路径：**VID4 单层 AADT 双路硬解**（两路 `MediaCodec` → `AImageReader` → 按相同时间戳配对 → Vulkan 展开 → 单双眼 Projection 层）。
- 8 档 `1728²–5184²`；流畅–超清彩色区为 `R/2`（外围 60%），超高清–传奇+ 为 `5R/12`（外围 40%）。
- 10-bit 优先线性 `RGBA16F`（97），8-bit 优先 sRGB（43/50）；支持 Vulkan 2×2 逐图元着色率时自动启用外围 VRS。
- 动态切档/格式收到 `CFG1` 后重建解码器与交换链并回 `RDY1`，不断 OpenXR 会话与音频。
- 地板平面识别：`XR_BD_spatial_plane`（边长 ≥ 0.6 m、面积 ≥ 1 m²、3 次稳定样本跨度 ≥ 1.5 s、极差 ≤ 15 mm，超时 15 s），失败回退 `LOCAL_FLOOR` / `STAGE`。
- 协议细节见 [protocol/README.md](../protocol/README.md)。

## 从源码构建

环境：JDK 21、Gradle 8.13、Android SDK 35、Build Tools 35.0.0、NDK 28.2.13676358、SDK CMake 3.22.1，设好 `JAVA_HOME`、`GRADLE_HOME`、`ANDROID_HOME` 后在仓库根目录运行：

```powershell
.\android\build.ps1
.\android\build.ps1 -Offline -Release
```

离线构建需提前把两个归档放进 `android/.xr-sdk/`（按 [CMakeLists.txt](CMakeLists.txt) 校验 SHA-256）：

| 文件 | 用途 |
| --- | --- |
| [openxr_loader_for_android-1.1.53.aar](https://repo.maven.apache.org/maven2/org/khronos/openxr/openxr_loader_for_android/1.1.53/openxr_loader_for_android-1.1.53.aar) | Khronos OpenXR C 头文件 |
| [pico-3.0.0.zip](https://sdk.picovr.com/developer-platform/sdk/PICO%20OpenXR%20SDK%203.0.0-20250422.zip) | arm64 `libopenxr_loader.so` |

直接运行 Gradle：

```sh
gradle -p android clean testDebugUnitTest assembleDebug testReleaseUnitTest assembleRelease
```

Release 产物为 `android/build/outputs/apk/release/psvrp-headset-release-unsigned.apk` 与 `android/input/build/outputs/apk/release/input-release-unsigned.apk`，**两者须用同一证书签名**。

### 安装到头显

```powershell
adb -s <序列号> install -r .\android\build\outputs\apk\debug\psvrp-headset-debug.apk

# 可选：接管旋钮或头显按键时安装
adb -s <序列号> install -r .\android\input\build\outputs\apk\debug\input-debug.apk
```

## 调试与联调

### ADB 直启 StreamActivity（调试包）

```powershell
adb shell am start -W -n moe.svr.psvrp.headset/.StreamActivity --es host 192.168.1.2 --ei port 9944 --ei seconds 20
adb logcat -s PVS
```

| 参数 | 作用（仅调试包有效） |
| --- | --- |
| `--ei seconds N` | 首帧提交后运行 N 秒退出 |
| `--ei predictionMs N` | 预测时间（0–100 ms，默认 50） |
| `--ez noEyePrompt true` | 跳过眼动授权与采集，强制固定中心 |
| `--ez noHandPrompt true` | 跳过手追授权与采集 |
| `--ez anchors true` | 启用空间锚点协商 |
| `--ez probe true` | 每 90 帧对交换链做 5×5 像素采样（`EYE_PROBE`） |
| `--ez focusSweep true` | 配合 `probe` + `noEyePrompt` 模拟四向扫视 |
| `--ez syntheticMic true` | 配合 `probe` 发每 100 ms 双极性测试脉冲（`PVS-Audio`） |

### JVM ↔ Rust 协议联调

单命令直接跑 `.\protocol\test.ps1`。需要手动分终端调试时：

```powershell
cargo build --locked -p psvrp-core
cargo build --locked -p psvrp-protocol --example check_psa1

# 终端 1（视频，追加 --native .\target\native\Release\pvr1-probe.exe 可走共享内存）
.\target\debug\psvrp-core.exe probe --port 37695
# 终端 2（音频 PSA1）
.\target\debug\examples\check_psa1.exe 37696
# 终端 3（等前两终端打印 LISTEN 后执行）
.\android\build.ps1 -Offline -ProbeOnly -ProbePort 37695 -AudioProbePort 37696
```
