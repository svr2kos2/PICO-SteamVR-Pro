# 原生驱动、Lighthouse 代理与 PVR1

- `pc/channel`（Rust）负责创建映射、写头姿、读编码帧。
- `include/pvr1.hpp` / `include/pvr1_windows.hpp`（C++20）定义布局检查和独占生产端。
- `driver/` 编译为 OpenVR 驱动 `psvrp_pro`：通过 SteamVR Direct Mode 收纹理，D3D11 合成后用 NVENC 或 AMF（实验）双路编码。
- `lighthouse-proxy/` 编译为 `psvrp_lighthouse`：仅在个人 SteamVR 环境按需加载，负责空间对齐与手柄融合。

## 构建与测试

在 Windows x64（PowerShell 7.3+、CMake 3.20+、VS 2022 C++、Windows SDK）仓库根目录运行：

```powershell
.\native\build-driver.ps1                    # 编译驱动/代理并跑 WARP 合成、位姿与接口测试
.\native\build-driver.ps1 -Offline -TestGpu  # 真实 D3D11 + NVENC 双路编码测试（不启动 SteamVR）
.\native\build-driver.ps1 -Offline -TestAmf  # AMD AMF 双路编码与热切换测试（不启动 SteamVR）
.\native\test.ps1                            # C++ ↔ Rust 真实跨进程共享内存与模拟场景测试
```

首次构建会按脚本锁定的 SHA-256 下载 OpenVR `v2.18.4`、`nv-codec-headers n13.0.19.0` 与 AMD AMF `v1.4.36` 头文件到 `target/native/driver-sdk`（可用 `-SdkDirectory` 指定）。`-Offline` 仅使用校验通过的缓存。

打包时须完整保留 `psvrp_pro\`（清单、`resources/`、`bin/win64/driver_psvrp_pro.dll` 与三份许可）和 `psvrp_lighthouse\`。NVENC / AMF 运行库从系统目录按需加载。

## 进程间约定（PVR1）

映射名默认 `Local\PSVRP_Pro_Stream_1`（带独立生产者互斥量，每次只允许一个主机和一个生产者）。整块映射为 `256 + 7680 × 3552 × 4` 字节，Windows x64 小端。

1. **启动与回执**：主机发布 `XRF1` 后再加载驱动（头显序列号 `PSVRP-PRO-HMD-1`，空间 ID `0x50565231`）。驱动初始化 D3D11 和编码器后回填 `vrserver` PID 与双眼参数；主机必须核对回执 PID 和原请求一致。
2. **位姿发布**：`publish_pose` 用奇偶序号保护（`release` 写、`acquire` 读），250 ms 超时视为过期。
3. **帧发布与 ACK**：编码线程仅在 `ack == frame_seq` 且为偶数时写帧槽；写齐元数据、码流和辅助平面后 `release` 发布下一偶数。Rust 复制完成后 `release` 回写 ACK（包括过期/非法帧，避免卡死生产端）。
4. **VID4 姿态节拍**：`trailer+524..579` 存上一份连续位姿与 PC QPC。`PostPresent` 在刷新边界前 1 ms 发布下一拍，`RunFrame` 仅负责启动/停顿维护。
5. **事件唤醒（实验室）**：核心在 `trailer+668/672/676` 填 PID 与 QPC，创建自动重置事件 `Local\PSVRP_Pro_Frame_<PID>_<QPC>`；驱动就绪后将 `+680` 置 `1`，发帧后通知。失败自动回退 1 ms 轮询。
6. **AUX1 常量辅助图**：核心在 `trailer+652` 写 `AUX1`。若本帧 RG8 恒为 `(255, 0)`，驱动可在 `trailer+656` 写 `frame_seq - 1`（奇数）跳过拷贝。

### 关键偏移表（`T = 256 + 8 MiB + 32`）

| 偏移 | 内容 |
| --- | --- |
| `0` / `4` / `8` | `PVR1` 标记 / 位姿序号 / 48 字节位姿 |
| `56` / `60` | 码率 / 帧率（90 Hz） |
| `64` / `68` / `72` / `76` / `80` / `88` / `96` | 帧序号 / 编码宽 / 高（VID4 为每眼）/ 视频长度 / 位姿 ID / 本机时刻 / 姿态与瞳距 |
| `128` / `132` / `136` / `140` | 编码模式 / 编码耗时 µs / ACK / 打包模式 |
| `144` / `148` / `152` / `160` | 眼动奇偶序号 / 接收 ms 低 32 位 / 眼动 ns / 世界坐标四元数 `xyzw` |
| `176` / `184` / `192` / `196` / `200` | 注视采样时刻 / 左眼焦区 / 投影参数 / Direct Mode 标志 / `quad_mode`（`0` 双眼，`1` 固定四视图，`2` 眼动四视图） |
| `256` / `256 + 8 MiB` | 视频载荷（左眼 + 右眼 + 小端 `u32` 左眼长度）/ 位姿到达 QPC |
| `T+4` / `T+224` | `PVS6` 标记 / 实时深度标志 |
| `T+256` / `T+352` / `T+368` / `T+460` | `XRF1` 请求 / 右眼焦区 / 视锥回执 / 生产者 PID |
| `T+484` / `T+488` | 焦区标志 / 主机请求 IDR 标志 |
| `T+492..516` | 单眼渲染宽高 / 双眼编码宽高 / 内外密度千分比 / 编码预设 |
| `T+520` | 输入标志：位 `0` EYE1、位 `1` OpenVR 输出、位 `2` 保留为零、位 `3` VID4，位 4 起为编码编号 |
| `T+524..579` | 上一份连续位姿与发布 QPC |
| `T+580` | VID4 在线调整能力位（基础 `3`，按 NVENC 增加 AV1/10-bit/打包位 `2..5`） |
| `T+584` / `588` / `592` / `608` / `612` | 请求编号 / 单眼参考边长 `R` / 总码率 Mbps / 预设 / 格式（`0` AVC、`1` HEVC、`2` AV1、`3` HEVC10、`4` AV1_10、`5..8` 打包模式） |
| `T+596` / `600` / `604` | 回复编号 / HRESULT（非法参数 `0x80070057`，NVENC `0x80040200+status`，AMF `0x80040300+res`）/ 当前帧配置编号 |
| `T+616` | 主机请求退出的 `vrserver` PID（驱动发一次 `VREvent_DriverRequestedQuit`） |
| `T+620` | 融合输入来源原子 `u32`（低字节左、次低字节右：`0` 未激活、`1` 手追、`2` Index、`3` 无追踪、`4` 仅输入、`5` 回退） |
| `T+624` | 浮窗保护开关（`1` 时在 VID4 长画布灰度带写未覆盖比例） |
| `T+628` / `T+632` | 透视投影请求（`0` 原始、`1` Space Pro 标定）/ 驱动回报（`0` 无、`1` 原始、`2` 标定、`3` 不可用回退） |
| `T+636` / `T+640` / `T+644` | 编码器偏好（`0` 自动、`1` NVENC、`2` AMF）/ 实际启用回报 / 失败 HRESULT |
| `T+648` | 头显输入原子字（字节 `0` 四键位图、字节 `1` 有符号旋转） |
| `T+652` / `T+656` | `AUX1` 标记 / 常量辅助图帧序号标记 |
| `T+668..680` | 事件唤醒 PID、QPC 低/高字与启用标记 |
| `T+688` | 驱动每 500 ms 回报 SteamVR 全局像素倍率，原子 `u32` 保存 `float` 位模式，0 表示未知。手动模式读 `steamvr/supersampleScale`，自动模式读 `GpuSpeed/gpuSpeedRenderTargetScale`。 |
| `T+4096` | `1920 × 888` RG8 辅助平面 |

## AADT 编码与会话内切换

档位与网格参数由驱动和头显共用 [aadt_profile.hpp](include/aadt_profile.hpp)（各档尺寸见[画面设置](../docs/streaming.md#画面设置)）。启动 `VideoConfig.input_flags`：`11` AVC、`27` HEVC、`43` AV1、`59` HEVC10、`75` AV1_10、`91` 打包 HEVC10、`107` 打包 HEVC8、`123` 打包 AV1_8、`139` 打包 AV1_10。启动和切档均须显式填写 `preset`（`1/3/5`）和编码编号。

- 左右眼各一个低延迟单遍 CBR 会话（关闭前瞻与 B 帧，GOP `500`，VBV 2 帧预算，码率各半）。
- **码率调整**：直接调用 `nvEncReconfigureEncoder`（不重建解码器）。
- **预设调整**：同画布重建编码器，从双路关键帧恢复。
- **档位 / 格式 / 色深 / 打包调整**：编码线程先准备新画布与新一对编码器（需同时容纳新旧两对会话，失败保持旧配置），完成后发 `frame_config_id` 并输出带参数集的关键帧。驱动调 `SetRecommendedRenderTargetSize` 通知 SteamVR；`VREvent_LensDistortionChanged` 用于刷新透视投影。
- SteamVR 2.19.7 设置页缓存每眼基准尺寸。仅当生效尺寸变化时，驱动在通知新尺寸后用一次原子批写将 `Prop_DisplayFrequency_Float` 写为相邻浮点值再写回 90 Hz，触发设置页重新取数。应用可能收到两次属性变化事件。这个兼容处理依赖 SteamVR 的事件行为，不改头显刷新率或超采样设置。
- **浮窗保护**：游戏首层透明度忽略，后续图层与系统单层（归属 `vrcompositor.exe`）的 alpha 累积写入 VID4 灰度带。

## 手追、融合与 Dashboard 光标

- **光束显示**　SteamVR 2.19.7 在初始化时读取线宽。个人模式有手追时，驱动通过 IVRSettings 临时将线宽置零，首次 PostPresent 后由 RunFrame 恢复原值，原来没有该键则移除。驱动清理时重试，核心在 vrserver 退出后检查残留零值。SteamVR 继续处理命中、光标和点击。融合驱动仅在当前手柄接管时发布尖端变换，托盘的 Dashboard 辅助进程用无输入的设备相对 Overlay 画光束。非融合手柄使用原生模型的 tip。

协商手追并创建内部 `PHN1` 后，核心启用 `driver_psvrp_pro.hands`，默认注册 `PSVRP-PRO-LEFT-1` / `PSVRP-PRO-RIGHT-1`（已融合侧由代理注册）。每手将 26 个 OpenXR 关节转为 31 根 SteamVR 骨骼（超过 150 ms 判失追）。

- **融合代理**：通过 `PSVRPFusionPulseV1` 与头显驱动共享 `PHN1`、`PRT1` 和菜单可见性。匹配逻辑与适配方法见[手柄融合适配指南](../docs/controller-fusion.md)。
- **输入代理**（[fusion_input.h](lighthouse-proxy/fusion_input.h)）：转发 OpenVR 输入接口 004/005，切回手追时清零实体按键模拟量，重新拿起重放最新值。仅合并本机 Dashboard 操作（`psvrp_claim` / `psvrp_primary` / `psvrp_smooth` / `psvrp_steps`）；切手或换射线时延 35 ms 发点击避免丢首次按下。
- **激光归属**（[laser_focus.h](include/laser_focus.h) 与 [dashboard.hpp](include/dashboard.hpp)）：左右手独立，握手时 `PSVRP_PRO` 控制器在 `PostPresent` 同步提交掌心与 `/pose/psvrp_gaze`（射线原点在头部中心，参考点 1.5 m，拖动期间丢追保留一帧射线避免 `(0, 0)` 松开）。私有实例手追会话将 `dashboard.laserRayWidthScale` 设为 `0`。
- **临时空间**：用户配置无 `0x50565231` 记录时，驱动通过 `Prop_DriverProvidedChaperoneJson_String` 提供原地占位空间。

### 手势输出与光标

核心在 SteamVR 进程外跑 Wasm 手势，写入私有映射 `Local\PSVRP_Pro_Routes_1`（**`PRT1`，9248 字节**）：

- **32 字节头**：序号、`PRT1`、版本 `1`、长度、`component_count`、左右手捏合位图（各 1 字节，低两位食/中指，2 字节预留）、`pose_id: u64`。
- **最多 96 条记录**（每条 96 字节）：驱动仅消费与 `PHN1` 匹配同一 `pose_id` 的新鲜样本。更改组件清单后需重启 SteamVR。

| 类型 | OpenVR 组件 | 取值 |
| --- | --- | --- |
| 按钮 | `/input/<name>/click` | `0` / `1` |
| 扳机 | `/input/<name>/value` | `0..1` |
| 摇杆 | `/input/<name>/x`, `y` | `−1..1` |
| 触控板 | `/input/<name>/x`, `y`, `touch` | 两轴 + 触摸状态 |
| 位姿 | `/pose/<name>` | 按 `inverse(设备位姿) × 模块位姿` 转成局部偏移 |

### 应用输入

应用可在 SteamVR Input 绑定以下组件（默认无游戏映射）：

| 设备 | 组件路径（`/input/<名称>`） | 语义 |
| --- | --- | --- |
| 左/右手 | `psvrp_optical` | 当前为有效光学手追 |
| 左/右手 | `psvrp_held` | 当前为已握持且位姿有效的实体手柄 |
| 左/右手 | `psvrp_{left,right}_{index,middle,ring,little}_pinch`（兼容旧版无手别路径） | 四指捏合的 click、touch、force 和 x/y 或 value。PRT1 类型 6/7，数值顺序为点击、触摸、力度、X、Y |
| 头显 | `psvrp_ai`、`psvrp_crown`、`psvrp_volume_up`、`psvrp_volume_down` | 已授权并接管的实体按键（短按至少保持 40 ms） |
| 头显 | `psvrp_turn` | 旋钮旋转（`joystick.position.x = delta / 127` 限幅 `±1`，60 ms 回零） |

## OpenXR 四视图驱动侧

仅当环境变量 `PSVRP_QUAD_VIEWS=1` 且为非均匀采样时，驱动才发布 `Local\PSVRP_Pro_Quad5_<vrserver PID>` 并声明 `Prop_SupportsXrTextureSets_Bool`。

- `PVQ5` 的 `activeRender` 在双路编码器切换成功后原子更新。驱动按应用提交的 `render`、PID、交换链句柄、尺寸、格式、焦区和 90 ms 超时校验。
- **D3D11**：直读单采样 `RGBA8` / `BGRA8` typeless（按 sRGB 采样，兼容 SteamVR 2.19.7 传入的 `nSampleCount = 9`），用共享 fence 保护读完成。
- **D3D12 / Vulkan**：通过 Windows 共享纹理传递单采样 `RGBA8` / `BGRA8`（UNORM/sRGB）或线性 `RGBA16F`，用 D3D11 fence 同步读写。
- 详情与回归测试见 [tools/quad-views/README.md](../tools/quad-views/README.md)。

## Lighthouse 透明代理

`psvrp_lighthouse` 实现 `IServerTrackedDeviceProvider_004`，通过上游 `HmdDriverFactory` 复用用户已安装的定位驱动，并由 `alignment-agent.exe` 协调。完整机制与排查见[空间对齐](../docs/alignment.md)和[代理对照工具](../tools/lighthouse-probe/README.md)。
