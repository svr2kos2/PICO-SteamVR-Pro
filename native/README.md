# PVR1 共享内存与离线验证

`pc/channel` 中的 Rust 主机写入头显位姿并读取编码帧。`include/pvr1.hpp` 定义 C++20 生产端和布局检查，`include/pvr1_windows.hpp` 负责独占生产端及 Win32 映射。当前生产端由测试进程模拟，未接入 SteamVR、OpenVR 设备、显卡编码器或实际震动硬件。

## 运行

在仓库根目录运行。需要 Windows x64、Rust stable MSVC、CMake 3.20+、Visual Studio 2022 的 C++ 桌面开发工具与 Windows SDK。

```powershell
.\native\test.ps1
```

脚本将两个 C++ 程序编译到 `target/native/Release`，运行合成场景、Rust 单测和两个进程间的真实共享内存测试。单独运行 Rust 测试可用 `cargo test --locked -p psvrp-channel`。

- `reference-scene.exe` 检查 [参考场景](tests/reference_scene.hpp)。它用非连续的模拟设备索引注册两台基站、左右 Index 和一个腰部 Tracker。右手先注册，输入和震动分别验证左右路由。基站 0 的位置与原点不同。已知刚体变换将原始追踪坐标映射到站姿空间，右手系绕 +Y 转 90° 后平移，单位为米。参考坐标逐点列出，满足 `(x, y, z) → (z + 1.25, y - 0.125, -x - 2)`。这里验证的是测试数据和模拟接口，真实驱动兼容性与空间变换读取仍待实测。
- [Rust 联调程序](../pc/channel/examples/check_pvr1.rs) 启动 `pvr1-probe.exe --interop <映射名>`。两端校验双眼视锥、回执进程 ID、姿态、焦区、时间戳与两组独立的 HEVC、RG8 数据。第一次 ACK 前生产端必须拒绝覆盖。测试帧只含合成 NAL 头和标记字节，不能解码成图像。
- `pvr1-probe.exe --probe <映射名> <HEVC 文件>` 供 PC 回环测试使用。Rust 先创建映射并写入编号 1 的位姿。探针读取一个完整 Annex B 访问单元，构造对应的辅助平面，写入一帧后等待确认。探针回填的视锥只证明双方按同一布局读写。

## 进程间约定

1. Rust 在串流工作线程创建 `Host`，默认名常量为 `Local\PSVRP_Pro_Stream_1`。原生端使用同名映射和附加的生产者互斥量。每个映射只允许一个协作主机和一个生产者。新主机遇到已有映射立即失败。测试使用带进程 ID 的独立名字。
2. 需要逐眼视锥时，在启动生产者前调用一次 `set_optics`。原生端读取 XRF1 双眼数据，采用后填入 PID 和参数，最后发布回执标签。主机须将 `applied_optics` 的两个字段与目标进程和原请求逐一核对。更换视锥需要新映射。
3. `publish_pose` 用奇偶序号保护位姿与接收时刻。每个 32 位数据字都按 release 写入、acquire 读取。原生端单次读取前后检查序号。生产代码应使用 `fresh` 在本机毫秒时钟下检查 250 ms 有效期。QPC 和头显时钟不可直接相减。
4. 编码线程仅在 `ack == frame_seq` 且序号为偶数时复用帧槽。数据准备完成后才将序号置奇，写齐元数据、码流和辅助平面，再以 release 发布下个偶数。Rust 以 acquire 观察发布，复制完同一帧的所有内容后以 release 回写 ACK。生产端以 acquire 检查 ACK。压缩和网络发送使用 Rust 已持有的数据副本。
5. `try_frame` 单次轮询。过期帧及格式错误的已发布帧也会被确认，防止卡住生产端。首次接收、调用 `reset`、序号跳变或丢帧后，恢复点要求同一访问单元内的 VPS、SPS、PPS 和 IDR。`reset` 清除已有位姿，丢弃已发布或正在写入的旧帧。上层负责按会话隔离排队中的网络数据和编码任务。

## 布局与来源

Win64 本机小端。整块映射保留 `256 + 7680 × 3552 × 4` 字节。下表以映射起点为 0，`T = 256 + 8 MiB + 32`。偏移由 C++ 静态断言和跨进程读写共同检查。

| 字节偏移 | 内容 |
| --- | --- |
| 0、4、8 | PVR1 标记、位姿序号、48 字节位姿 |
| 56、60 | 码率与帧率 |
| 64、76、80、88、96 | 帧序号、HEVC 长度、位姿 ID、本机时刻、姿态与瞳距 |
| 128、132、136、140 | 编码模式、编码微秒数、ACK、打包模式 |
| 176、184、192、196 | 注视采样时刻、左眼焦区、投影视角参数、Direct Mode 标志 |
| 232、240、248 | 三个本机 QPC 计数 |
| 256、256 + 8 MiB | 3840 × 1776 HEVC 访问单元、位姿到达 QPC |
| T + 4、T + 224 | PVS6 扩展标记、实时深度标志 |
| T + 256、T + 352、T + 368、T + 460 | XRF1 请求、右眼焦区、视锥回执、生产进程 ID |
| T + 484、T + 4096 | 当前帧的焦区标志、1920 × 888 RG8 原始辅助平面 |

协议依据 PICO-SteamVR-Pro-Lab 的 `61db09dfdccfee9fe9934be6d8b7a4be2e48e0cc`，主要参考 `streaming/driver/{channel.h,eye_projection.h,foveation.h,nvenc.h}` 和 `streaming/host/{sources.py,desk_wire.py,optics.py}` 的字段、时序和取值范围。这里重新实现最小互通路径与合成测试，无需访问旧仓或安装第三方 VR SDK。