# OpenXR 交换链与驱动共享纹理实验

验证在应用尚未调用 `xrReleaseSwapchainImage` 时，驱动能否直接从 `CreateSwapTextureSet` 分配的纹理里读到高清区，以及 D3D12/Vulkan 跨进程共享纹理的同帧同步策略。

## 归还前可见性对比

环境：Windows x64、SteamVR/OpenXR `2.19.7`、RTX 4080 SUPER、`PSVRP_TEXTURE_PROBE` 独立测试驱动（单采样 RGBA8 sRGB，30 帧，中心标记读回）：

| 应用图像及提交范围 | D3D11 | D3D12 | Vulkan |
| --- | --- | --- | --- |
| 4 条交换链，仅提交两张底图 | 归还前四区命中 `30/30` | 仅见底图，归还前 `0/30` | 仅见底图，归还前 `0/30` |
| 横排图集，仅提交两个底图矩形 | 归还前四区命中 `30/30` | 仅见底图，归还前 `0/30` | 仅见底图，归还前 `0/30` |
| 横排图集，左右眼均提交整张图 | 归还前四区命中 `30/30` | 归还前 `0/30`，提交后 `29/29` | 归还前 `0/30`，提交后 `29/29` |

**结论**：D3D11 可直读驱动分配的交换链纹理；D3D12 / Vulkan 无法在归还前读到未提交的高清区，因此正式实现改用 Windows 共享纹理 + fence 同步传递高清区。

## 同帧匹配

D3D12 与 Vulkan 探针在归还前把高清区复制到共享纹理（12 个环形槽位），同时对比“直接取最近完成”和“按本次提交内容编号取图 + GPU 等 fence”两种策略。

- **同步模式（`-Timing`）**：7 组负载（3 ms–38 ms 突发、延后提交、重用图像）实测错配均为 `0`（合计 3,121 帧）。
- **异步 GPU 队列模式（`-GpuQueue`）**：共 **7,958 次有效提交**：

| GPU 复制放行条件 | 提交间隔中位数 | 直接取最近完成（会错配） | 按本次提交取图（实测错配） |
| --- | ---: | ---: | ---: |
| 无人为延迟 | `11.04–11.18 ms` | `0 / 540` | `0 / 540` |
| `3 ms` | `11.08–11.17 ms` | `180 / 1,440` | `0 / 1,440` |
| `10.5 ms` | `10.95–11.30 ms` | `1,346 / 1,432` | `0 / 1,432` |
| `16 ms` | `16.44–17.00 ms` | `959 / 959` | `0 / 959` |
| `25 ms` | `25.65–26.08 ms` | `623 / 623` | `0 / 623` |
| `4 ms` + 每 9 次 `38 ms` 突发 | `11.02–11.17 ms` | `1,136 / 1,165` | `0 / 1,165` |
| `3 ms`，延后提交 | `22.20–22.27 ms` | `0 / 721` | `0 / 721` |
| `3 ms`，含重用图像 | `11.05–11.24 ms` | `792 / 1,078` | `0 / 1,078` |

*(直接取最近完成有 **5,036 / 7,958** 次错配；按内容编号取图 + 等 fence 为 **0 / 7,958**。)*

### 三条实现规则

1. 归还图像前安排复制，在转发 `xrEndFrame` **之前**发布本次实际引用的内容编号、槽位与 fence 完成值（区分提交序号和图像内容编号）。
2. 驱动按会话与提交内容选槽位，在 GPU 上等对应 fence，并在读完后通知写端避免提前覆盖环形缓冲。
3. 无法可靠关联时直接回退双眼底图，不对异常生产者无限等待。

## 复测命令

保持 `dist\PSVRP.exe` 监听、退出游戏和 SteamVR（结果位于 `target/texture-lab/session-*/`）：

```powershell
./tools/quad-views/texture_probe/build.ps1
foreach ($api in 'd3d11','d3d12','vulkan') {
    ./tools/quad-views/test.ps1 -TextureApi $api
    ./tools/quad-views/test.ps1 -TextureApi $api -Packed
    ./tools/quad-views/test.ps1 -TextureApi $api -Packed -FullRect
}

node --test tools/quad-views/texture_probe/analyze.test.mjs
foreach ($api in 'd3d12','vulkan') {
    foreach ($packed in $false,$true) {
        ./tools/quad-views/test.ps1 -TextureApi $api -Packed:$packed -Timing
        ./tools/quad-views/test.ps1 -TextureApi $api -Packed:$packed -GpuQueue
    }
}
```

分析工具：`node tools/quad-views/texture_probe/analyze.mjs --json <*.out>`。
