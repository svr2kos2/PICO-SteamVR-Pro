# PICO OpenXR 图层采样探针

独立的本地测试 APK，用 Vulkan 渲染合成条纹图，验证 PICO 运行时如何采样与合并多层 OpenXR 投影。不依赖解码器、串流、SteamVR、眼动或麦克风。

## 构建与运行

在仓库根目录执行（需已配置与[头显端](../../android/README.md#从源码构建)相同的 Android SDK/NDK/JDK 和 OpenXR 缓存）：

```powershell
./tools/layer-probe/build.ps1
$device = '你的设备序列号'
$app = 'dev.svr2k.layerprobe'
adb -s $device install -r target/layer-probe/layer-probe.apk
adb -s $device shell am force-stop $app
adb -s $device shell am start -W -n "$app/.MainActivity" --ei mode 9
```

固定模式 90 秒后自动退出；不传 `mode` 时每 8 秒轮播全部模式。卸载：`adb -s $device uninstall $app`。

| Mode | 单眼全视场尺寸 | 图层与测试图 |
| --- | --- | --- |
| `0 / 2 / 4` | `960×888` / `2592×2400` / `3840×3552` | 直接画在全视场单层 |
| `1 / 3 / 5` | 同上三档 | 第二层独立双眼 Projection |
| `6 / 7` | `960×888` / `3840×3552` | 每眼一张 Quad（距 10 m） |
| `8` | 无全视场层 | 仅窄视角 Projection |
| `9 / 10` | `2592×2400` | 左右半边分别用全视场与独立 Projection（10 对调） |
| `11` | `960×888` | 故意欠采样的对照分屏 |
| `12` | `2592×2400` | 运动方向对照（右侧为独立窄层） |
| `13` | `3840×3552` | 高频运动对照（右侧为独立窄层） |

每个细节层覆盖 `30° × 30°`（`1536×1536` 像素/眼），固定视线中心，带逐帧移动标记。

## 怎么看结果

- **静态清晰度（模式 11 → 9 → 10）**：青色下划线标出独立层那一侧。7 行条纹自上而下为 `3 / 6 / 9 / 12 / 14 / 17 / 20` cycles/unit。`2592` 宽全视场中心采样率为 `20.73` samples/unit，17 和 20 行会混叠成粗条纹；窄层为 `50.02` samples/unit，应能显示正确细条纹。对调左右（9 vs 10）可排除镜片不同位置的干扰。
- **运动方向（模式 12 / 13）**：3 行条纹每 30 帧推进 1 周期，顶部为方向参照。混叠严重时下方条纹表观漂移方向会反转。

## 运行时追踪与空间镜像分析

```powershell
adb -s $device shell dumpsys xrtruntime info_only
adb -s $device shell atrace -a com.pico.xr.openxr_runtime -b 8192 -t 1 gfx |
    Select-String 'RenderMeta|Layer Merge Shader|BindFBO|num_layers:|Projection layer|Quad layer'
adb -s $device logcat -d -t 4000 -s LayerProbe:I PxrMetric:I
```

抓空间镜像 PNG 并量化频谱（注意避免安全边界弹窗额外多出一层 Projection）：

```powershell
pico-cli capture screenshot --device $device --spatial --size 3840x3552 --out target/layer-probe/test.png
$m = ./tools/layer-probe/analysis.ps1 target/layer-probe/test.png
$m | Select-Object Valid, Reason, ModeId, ScaleX, Nyquist
$m.Bands | Format-Table Frequency, Resolvable, Contrast, R2, PeakFrequency, PeakContrast
```

## 实测结论（PICO Space Pro，PICO OS 6.4.0 / XRRuntime 2.2.0）

- **镜像截图**会先重采样到 `2592` 宽网格（模式 9/10 的镜像两侧出现相同粗混叠，因此**不能用镜像截图代替镜片内观察**）。
- **镜片内实测**：
  - 模式 9/10 中，全视场侧呈现粗混叠带，独立 Projection 侧呈现细条纹，且随对调跟随独立层。
  - 模式 12 中，全视场侧明显反向漂移，独立层侧与原输入同向。
  - 模式 13（`16.5 / 18` cycles/unit）已接近人眼与光学分辨极限，观察者难以逐行辨认。
- **结论**：运行时并非简单地把多层统一压进 `2592` 宽缓冲再渲染，支持通过独立 Projection 层保留更高局部角分辨率。
