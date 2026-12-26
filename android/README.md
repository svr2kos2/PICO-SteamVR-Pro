# PSVRP 头显端

本阶段交付一个 Android 原生诊断应用，包名为 `dev.svr2k.psvrp.headset`。安装包只声明网络权限，和实验版使用不同的数据目录。当前可验证首帧的协议和解码路径。真实设备配对、OpenXR 投影与头手追踪、连续播放和录音设备接入留到串流阶段。

## 构建与离线测试

需要 JDK 21、Gradle 8.13、Android SDK Platform 35 和 Build Tools 35.0.0。将 `JAVA_HOME`、`GRADLE_HOME`、`ANDROID_HOME` 分别指向安装目录。Windows 构建脚本也会查找 Android Studio 自带的 JDK、默认 SDK 和已有的 Gradle 8.13 二进制分发缓存。无需仓库内的 Gradle 启动器二进制文件。

在仓库根目录执行以下命令。首次构建允许 Gradle 从配置的软件仓库获取依赖。待本地依赖齐备，可加 `-Offline`。

```powershell
.\android\build.ps1
.\android\build.ps1 -Offline -Release
```

默认生成 `android/build/outputs/apk/debug/psvrp-headset-debug.apk`，使用本机 Android 调试签名。发布构建生成 `android/build/outputs/apk/release/psvrp-headset-release-unsigned.apk`，需另行签名才能安装。此前两条命令都会运行相应变体的 JVM 单测。也可使用 Gradle 直接清理并重建。

```sh
gradle -p android clean testDebugUnitTest assembleDebug testReleaseUnitTest assembleRelease
```

单测覆盖协议样本、视锥回执、重连和序号、截断数据、长度上限、辅助平面校验、HEVC 参数集及音频协商。构建和 JVM 测试不需要连接头显、启动 SteamVR 或访问音频设备。

## 连接诊断

- **本地自检** 从随包的四个合成样本读取配置、视锥回执和画面，并比对发出的视锥与位姿。随后由系统 MediaCodec 将 HEVC 帧输出到预览区域，预期左眼蓝色、右眼橙色。JVM 测试只检查码流，预览需在设备上验收。
- **测试连接** 使用手动输入的私网或回环 IPv4 地址，发送合成视锥及位姿，接收一帧并断开。只对与本地样本一致的视频和辅助数据执行预览。随仓 Rust 测试主机只监听本机回环，跨设备连接需要另外提供兼容的测试端点。正式串流需先完成独立的配对认证，不能直接复用这个诊断入口。
- **取消** 或离开页面会关闭连接。每次连接重新创建协议状态，迟到的回调不能覆盖下一次测试的结果。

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

视频联调核对 PVS9、XRF2、POS1、FRM9 的字段、解压后的辅助面和 HEVC 字节。音频联调用三条独立回环连接依次验证仅播放、仅麦克风和双向模式。PSA1 使用标准 JCE 接口。每次协商生成随机数，每个方向维护自己的分包计数。每包 10 毫秒的 48 kHz PCM16 静音样本，立体声下行为 1920 字节，单声道上行为 960 字节。关闭的方向仅传带认证的空心跳。测试共享向量只在 JVM 测试源码和 Rust 测试程序中使用。

## 来源与依赖

- 协议布局参考实验仓提交 `61db09d` 中的 `streaming/client/src/main/java/dev/svr2k/psvrpxr/stream/StreamProtocol.kt`、`AudioWire.kt` 及对应 PC 协议实现。按当前基础功能重新组织，不依赖原仓文件。
- [合成协议样本](../protocol/fixtures/)来自仓库内的[生成脚本](../protocol/generate.ps1)。构建直接读取已有样本，无需安装视频编码工具。
- 构建使用 Android Gradle Plugin 8.13.2 和 Kotlin 2.1.20。应用使用系统 Android API 与 Kotlin 标准库，JUnit 4.13.2 仅用于本地测试。仓库中不包含私有签名、设备身份或录音。
