# 本机输入共享内存（PIN1 与 PHN1）

在 PC「设置 → 共享输入数据」开启（默认关闭，立即生效并保存）。开启且串流服务运行时，同一 Windows 登录会话的应用可以只读打开两块内存映射获取头姿、瞳距、合并视线与双手关节，无需加载 SteamVR 或 OpenXR。

- 等待连接、断线、关闭共享或停止服务时快照立即清空（重新开启后可复用原映射视图）。
- SteamVR 眼动、骨骼、Dashboard、四视图和注视点编码独立工作，不受此开关影响。
- 手势模块在核心内通过私有 `PRT1` 输出，公开 `PHN1` 不含私有字段。

## 快速接入

运行只读诊断程序（仓库根目录）：

```powershell
.\native\build-scene.ps1 -InputsOnly
.\target\native\scene\inputs.exe --seconds 10
```

退出码：`0` 收到新鲜头姿，`2` 期间无有效头姿，`1` 参数错误。

C++20 可直接引入 [psvrp_inputs.h](../native/include/psvrp_inputs.h)（`PIN1`）或 [psvrp_hands.h](../native/include/psvrp_hands.h)（`PHN1`）：

```cpp
#include "psvrp_inputs.h"

void update(psvrp::inputs::Reader& reader) {
    if (!reader.open()) return;  // 服务未启动时可重试
    auto sample = reader.poll();
    if (!sample) return;         // 断开、过期或读写冲突
    float height = sample->position[1];
    if (sample->flags & psvrp::inputs::gaze_valid) {
        float horizontal = sample->gaze_in_head[0]; // 正数朝右
    }
}
```

## 二进制布局

Windows x64 小端，IEEE 754 `f32`。右手坐标系：`+X` 右、`+Y` 上、`−Z` 前，位置单位米，四元数按 `xyzw` 排列。原点由头显端确定，未叠加 SteamVR 房间偏移。

### 头姿与视线：`Local\PSVRP_Pro_Inputs_1`（PIN1，128 字节）

| 偏移 | 类型 | 含义 |
| ---: | --- | --- |
| 0 | `u32` | 发布序号（偶数可读，允许回绕） |
| 4 | 4 字节 | ASCII `PIN1` |
| 8 / 12 | `u32 × 2` | 版本 `1`、长度 `128` |
| 16 | `u32` | 发布者 PID（空快照为 `0`） |
| 20 | `u32` | 位 `0` 头姿有效，位 `1` 视线有效（忽略未知位） |
| 24 | `u64` | PC 发布时刻 `GetTickCount64()`（毫秒） |
| 32 | `u64` | 本次会话的头姿序号 |
| 40 | `u64` | 头显端头姿样本时间（纳秒，不可与 PC 时钟相减） |
| 48 | `f32 × 3` | 头部位置 `xyz` |
| 60 | `f32 × 4` | 头部朝向四元数 `xyzw` |
| 76 | `f32` | 瞳距（米） |
| 80 | `u64` | 头显端眼动样本时间（纳秒，无效为 `0`） |
| 88 | `f32 × 4` | 同追踪空间下的视线朝向四元数 `xyzw` |
| 104 | `f32 × 3` | 头部局部空间合并视线单位向量，正前为 `(0, 0, −1)` |
| 116 | 12 字节 | 预留，忽略 |

仅提供合并视线，不含双眼独立方向、注视深度、眼睑或瞳孔数据。

### 双手快照：`Local\PSVRP_Pro_InputHands_1`（PHN1，1608 字节）

前 128 字节沿用 `PIN1` 布局（签名改为 `PHN1`，长度 `1608`），共 402 个对齐的 32 位字。偏移 `128` 为手部采样时间（`u64` 纳秒），偏移 `136` 和 `872` 分别为左手和右手（每手 736 字节）：

| 手内偏移 | 类型 | 含义 |
| --- | --- | --- |
| 0 | `u32` | 低 26 位对应 OpenXR 默认关节序号，位置和方向均有效时置位 |
| 4 | `f32` | 拇指与食指捏合强度（0–1） |
| 8 | `26 × 7 f32` | 各关节位置 `xyz`（米）与朝向 `xyzw`（与头姿同坐标系） |

## 无锁读取规则

1. 用 `OpenFileMappingW(FILE_MAP_READ, FALSE, ...)` + `MapViewOfFile` 只读映射。
2. `acquire` 原子读发布序号，奇数则放弃重试；逐个原子读完其余 32 位字，再读一次序号；两次相同且为偶数才解析本地副本。
3. 校验签名、版本、大小、PID 和有效位。按 PC `GetTickCount64()` 检查时效：**头姿超过 250 ms、手部超过 150 ms、视线超过 90 ms 即视为过期**（序号不变时也必须检查）。
4. 任一侧手有效掩码为零时立即清空该手状态。

共享映射使用进程默认权限，未提供逐应用授权。映射创建失败会在设置页提示，不影响串流。
