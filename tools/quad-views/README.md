# PC OpenXR 四视图（Quad Views）

## 使用流程

1. 将 SteamVR 设为当前 OpenXR 运行时，在 `dist\PSVRP.exe` 的「画面」开启「OpenXR 四视图」（默认关闭），**下次启动 SteamVR 生效**。
2. 等面板显示「正在串流」，再以 OpenXR 模式启动支持四视图的游戏（支持 D3D11 / D3D12 / Vulkan）。已打开的游戏需要重启。
3. 观察面板模式状态：「普通双眼」「四视图 · 固定中心」「四视图 · 眼动跟随」。

- **DCS World**：VR 设置中同时勾选「使用四视图」和「跟踪眼睛位置」并重启游戏。
- **动态视锥**：对请求 `XR_VARJO_quad_views` 但未请求 `XR_VARJO_foveated_rendering` 的游戏（如《僚机计划》），PSVRP 默认在 `xrLocateViews` 中随眼动平移高清视锥。

## 视锥、分辨率与图形接口

- 每次创建 OpenXR 实例时读取当前生效的单眼参考边长 `R`：底图边长为 `R × 外围密度`（对齐到 8），高清图覆盖各轴切线 `1/3`（边长 `R/3`）。以传奇+为例：底图 `2072²`、高清图 `1728²`（原始渲染像素约为完整双眼 `5184²` 的 27%）。
- **热切档位**：等面板「当前会话」显示新档位后启动新游戏即用新尺寸；已在运行的游戏保留原交换链，重启游戏即可更新。
- **D3D11**：直读单采样 `RGBA8` / `BGRA8` typeless（按 sRGB 采样，支持横排图集或四条独立交换链），配合[读完成 fence](read_fence.h)。检查 D3D11 时请先收起 SteamVR Dashboard，否则 SteamVR 会直接提交已合成的双眼画面而跳过驱动匹配。
- **D3D12 / Vulkan**：通过 Windows 共享纹理传递单采样 `RGBA8` / `BGRA8`（UNORM/sRGB）或线性 `RGBA16F`（Vulkan 需 1.1 + Win32 外部内存/信号量扩展），用 D3D11 fence 同步读写。
- 缺少查询、位姿不一致或纹理不可用时自动退回双眼底图。

## 注册范围

开启后，仅在默认 OpenXR 运行时为 SteamVR 的会话期间，将 [automatic.json](automatic.json) 临时登记到当前用户的 `HKCU\SOFTWARE\Khronos\OpenXR\1\ApiLayers\Implicit`，退出会话自动清理（异常退出会在下次从同目录启动时清理残留）。请勿与其他四视图层同时启用；运行禁止第三方层的游戏前请关闭并重启 SteamVR。

## 正式链路验证

在 SteamVR/OpenXR `2.19.7`、RTX 4080 SUPER 与模拟头姿/眼动下验证（用 FFmpeg 解码检查底图和高清图共 4 个帧号）：

### 热切档位

| 接口与布局 | 编码 | 参考边长 `R` | 重开后底图 / 高清图 | 帧号一致 / 错位 |
| --- | --- | ---: | ---: | ---: |
| D3D11 横排 | AVC | `3120 → 5184` | `2072 / 1728` | `252 / 0` |
| D3D11 独立 | AVC | `5184 → 1728` | `1040 / 576` | `215 / 0` |
| D3D12 横排 RGBA16F | HEVC | `5184 → 2592` | `1552 / 864` | `129 / 0` |
| Vulkan 独立 | HEVC | `2592 → 3120` | `1248 / 1040` | `117 / 0` |

### 固定档位

| 接口 / 布局 | 编码 | `R` | 帧号一致 / 错位 |
| --- | --- | ---: | ---: |
| D3D11 横排（含跟随→固定→跟随） | AVC | `2592` / `3120` | `145 / 0`、`180 / 0` |
| D3D11 独立 | HEVC | `5184` | `117 / 0` |
| D3D12 独立 / 横排 RGBA16F | HEVC / AVC | `3120` / `2592` | `72 / 0`、`83 / 0` |
| Vulkan 横排 RGBA16F / 独立 / 独立 RGBA16F | AVC / AVC / HEVC | `2592` / `3120` / `1728` | `82 / 0` × 3 |

## 开发者独立复测

底层共享纹理匹配实验见 [texture_probe/README.md](texture_probe/README.md)。先打开 `dist\PSVRP.exe` 保持监听、关闭 SteamVR 和游戏（构建脚本输出到 `target/quad-lab`，不替换 `dist`）：

```powershell
./tools/quad-views/build.ps1
./tools/quad-views/test.ps1 -Verify           # 四条独立交换链（默认 2592 AVC，需 FFmpeg）
./tools/quad-views/test.ps1 -Verify -Packed   # 单张横排图集
```

常用参数：`-RenderSize 5184`、`-Codec hevc`、`-Headset`（等头显连接显示约 30 s 测试图，不可与 `-Verify` 同用）。

### 自动模式回归

```powershell
./tools/quad-views/texture_probe/build.ps1
./tools/quad-views/test.ps1 -Integration -TextureApi d3d11
./tools/quad-views/test.ps1 -Integration -TextureApi d3d11 -Packed -SubmittedFov
./tools/quad-views/test.ps1 -Integration -TextureApi d3d11 -Packed -RenderSize 3120 -SwitchTo 5184
foreach ($api in 'd3d12','vulkan') {
    ./tools/quad-views/test.ps1 -Integration -TextureApi $api
    ./tools/quad-views/test.ps1 -Integration -TextureApi $api -SubmittedFov
    ./tools/quad-views/test.ps1 -Integration -TextureApi $api -Packed
    ./tools/quad-views/test.ps1 -Integration -TextureApi $api -Float16
}
./tools/quad-views/test.ps1 -Integration -TextureApi vulkan -Float16 -Packed
```

### 《僚机计划》复测

```powershell
./tools/quad-views/test.ps1 -Headset -FollowGaze -ProjectWingman 'E:\Games\SteamLibrary\steamapps\common\Project Wingman\ProjectWingman.exe'
```

`-FollowGaze` 会向本次游戏进程树注入 `PSVRP_QUAD_FOLLOW_GAZE=1` 以启用眼动跟随；省略则测固定中心。日志输出在会话目录的 `views.log` 和 `driver.log`。
