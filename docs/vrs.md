# NVIDIA VRS 测试与 OpenVR 眼动

本页说明独立 D3D11 VRS 测试场景 [vrs_bench.cpp](../native/tests/vrs_bench.cpp) 以及 OpenVR 眼动注视点渲染（以 *Half-Life: Alyx* 为例）的联调方法。常规串流不需要 NVAPI。

> 正式的 PC OpenXR 四视图渲染见 [tools/quad-views/README.md](../tools/quad-views/README.md)。

## 构建与运行 `vrs_bench`

在仓库根目录执行（首次构建会按固定版本下载 OpenVR 和 NVAPI 到 `target/native/scene`，缓存齐全后加 `-Offline`）：

```powershell
.\native\build-scene.ps1 -Vrs
.\target\native\scene\vrs_bench.exe --bench       # 离屏 GPU 对照（无需头显或 SteamVR）
.\target\native\scene\vrs_bench.exe --seconds 60  # 实机运行（需先连接 PSVRP 并允许眼动，1–120 秒）
```

着色率图以 `16 × 16` 像素为单位：高清区（各轴占 `25%` 并外扩 `5%`）用 `1×1`，左右 `2×1`，上下 `1×2`，四角 `2×2`。每只眼睛单独绑定并解绑状态，避免右眼沿用左眼图。眼动超过 90 ms 未更新或失效时回中。

实机运行时注视中央橙色点再看四周青色圆环；如果日志只有 `fallback` 增长，检查头显佩戴与眼动权限。

### RTX 4080 SUPER 离屏实测

驱动 `621.01`，每档连续三轮（每轮 96 对有效 GPU 时间戳，仅计绘制 + 着色率图上传 + 状态切换）：

| 单眼尺寸 | 普通着色 | 动态 VRS | 绘制耗时下降 |
| --- | ---: | ---: | ---: |
| `3840 × 3552` | `0.299–0.301 ms` | `0.154–0.155 ms` | `48.3%–48.6%` |
| `5760 × 5328` | `0.641–0.674 ms` | `0.317–0.333 ms` | `50.5%–50.6%` |

## OpenVR 眼动输出与 *Half-Life: Alyx*

串流期间头显驱动常开 `/eyetracking` 输入组件并声明 `Prop_SupportsXrEyeGazeInteraction_Bool`，把世界空间视线转到头部局部空间上报（单合并视线，超时 90 ms 清除有效标记）。

1. 连接头显并允许眼动，在 Alyx 中开启「选项 → 性能 → 高级性能 → Foveated Rendering」。
2. **调试窗口位置**（可选）：临时加启动参数 `+vr_vrs 1 +vr_vrs_eye_tracked 1 +vr_vrs_debug 1` 会把中间采样带画黑，方便观察注视区是否跟眼（用完删掉，游戏可能保存 `vr_vrs`）。
3. **后台探针**（无需 NVAPI）：

```powershell
.\native\build-scene.ps1
.\target\native\scene\eye_centers.exe --seconds 15
```

该探针在已有 PSVRP 会话中对比 `GetEyeTrackedFoveationCenter` 与显式投影返回值，并对照当前编码焦点方向。

## 双模式游戏

如 *Falcon BMS 4.38.2* 等游戏允许玩家在 VRS 和 D3D11 Quad Views 之间二选一；PSVRP 不替游戏切模式。游戏用 VRS 提交双眼画面时，面板仍显示「普通双眼」。
