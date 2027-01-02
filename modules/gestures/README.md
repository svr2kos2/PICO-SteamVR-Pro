# 手势模块

PC 核心把头姿、双手关节和模块输入交给无导入的 Wasm 模块，用户在「输入」页把模块输出绑定到 SteamVR 设备、PSVRP 功能或其他模块输入。模块拿不到原始视线、窗口句柄或 SteamVR 接口。

## 预装模块

两个预装模块都独立处理左右手。

| 模块 | 右手输出 | 左手输出 | 默认效果 |
| --- | --- | --- | --- |
| [四指捏合](pinch.rs) | `index`、`middle`、`ring`、`little` | 同名加 `left_` 前缀 | Dashboard 用食指点击拖动、中指锁定并滚动。无名指和小指由用户绑定 |
| 兼容输出 | `strength`、`movement` | `left_strength`、`left_movement` | 原食指力度和中指手掌摇杆，保留旧路由与 Dashboard 功能 |
| [双指滑动](swipes.rs) | `right_down`、`right_up` | `down`、`up` | 双指掌心朝下下滑打开菜单，朝上上滑关闭（约 100 ms 脉冲） |

### 四指捏合设置

在「输入 → 四指捏合 → 设置」选择每根手指的模式。左、右手两列独立设置，点击「摇杆」或「扳机」可切换。修改模式需要重启串流，现有个人绑定仍由 SteamVR 保存。旧模式绑定的轴需要按新模式重新指定。两种模式均提供按键、触摸和力度。食指力度取自头显，其他手指按指尖距离估算。

- 先张开再捏合。每只手同时只认一指，取捏合时的掌心位置为中心，头部水平朝向为前方。
- 四根手指各设一个到拇指指尖的触发距离，左右手共用，点「应用」立即生效。食指默认 22 mm，中指、无名指和小指默认各 20 mm。
- 松开和重置分别以各指的触发距离为基准，默认加 5 mm 和 3 mm。例如中指设为 20 mm 时，超过 25 mm 松开，达到 23 mm 即满足重置距离。想让连续捏合必须张开得更远，可把重置差值调到大于松开差值。
- 食指仍结合头显力度判断。力度达到 80% 或距离不超过 15 mm 时才允许触发。力度低于 45% 且距离同时超过 23 mm 和食指触发距离时，可以提前松开。再次捏合需距张开至少 25 ms、距松开至少 60 ms，两段时间可以重叠。
- 向前或向下推为 `+Y`，向后或向上拉为 `−Y`，向右为 `+X`。径向死区默认 6 mm，8 cm 满量程，限制在单位圆内。
- 虚拟手柄的 VRChat 默认绑定用中指摇杆控制左手移动和右手转向。融合时请在 SteamVR 手势绑定页给摇杆的「位置」指定游戏动作。中指滚动只用于 Dashboard，手势不会写入 Index 实体摇杆。
- PSVRP 和模块之间用每根手指的点击信号。SteamVR 同侧手柄用复合输入源。食指和中指的原始应用点击独立于 Dashboard 目标。
- 手势配置 v6 加载 v4 时会合并原食指与中指的启用状态和输出目标。加载 v5 时会把原来的共用模式分别复制给左手和右手。旧绑定路径继续提供，编辑器默认隐藏兼容项。公开 `PHN1` 不变。

## 导入与绑定

1. 在「输入 → 导入模块」选 `.wasm` 文件（新导入默认停用且未绑定）。
2. 点输出右侧的目标标签勾选一个或多个兼容目标后点「应用」（「清空 → 应用」取消全部绑定）。
3. 启用模块。若提示设备配置变更，退出游戏后在「概览」停止并重启串流让 SteamVR 重新注册组件。

限制与规则：

- 最多保留 **8 个模块**（含 2 个预装），每个输出最多 **12 个目标**，SteamVR 设备输入源合计最多 **96 个**。
- 可选目标类型：
  - **SteamVR 设备**：`steamvr.hmd`、`steamvr.left`、`steamvr.right`（支持全部 5 种类型，具体游戏动作在 SteamVR Input 中绑）。
  - **PSVRP 功能**：`button` 可切换透视/麦克风静音或按次增减 10% 的透视不透明度或串流音量。`trigger` 可连续调节这两项。多按钮按 OR 触发，多力度取最大值。
  - **模块输入**：`module:<模块 id>:<输入 id>`，须同类型、单来源、禁止循环依赖。
- 「恢复默认」会恢复预装模块及其默认绑定，并将已导入模块停用并清空绑定（不删文件）。

## 编译与试用示例

```powershell
rustup target add wasm32-unknown-unknown
.\modules\gestures\test.ps1
```

脚本运行单元测试并把 4 个模块编译到 `target/gestures/`：

- **手腕倾斜示例**（`example.wasm` / [example.rs](example.rs)）：把「右手垂直倾斜」绑到 `SteamVR · 右手` 并启用；右手拇指捏无名指，上下抬压指根输出 `joystick` Y 轴。
- **手掌位姿示例**（`relay.wasm` / [relay.rs](relay.rs)）：在「四指捏合 → 右手食指捏合」里额外勾选 `手掌位姿示例 · 按住跟踪` 并启用；捏住右手食指时会同时输出「跟踪中」与「右手掌」`pose`。

## 编写自定义模块

将 [sdk.rs](sdk.rs) 和你的 `.rs` 文件放同一目录，用 `sdk::export!` 声明模块，实现 `Gesture<N>` 的 `INITIAL` 与 `recognize`。独立编译（无需第三方依赖）：

```powershell
rustc --edition 2024 --target wasm32-unknown-unknown --crate-type cdylib -C panic=abort -C opt-level=3 -C strip=symbols example.rs -o example.wasm
```

## Wasm ABI v2

[宿主](../../pc/core/src/gestures/wasm.rs)加载无导入项、无 WASI 的 wasm32 二进制。上限：文件 **512 KiB**、线性内存 **4 MiB**、表 **1024 项**、初始化与每帧各 **100,000 fuel**。异常、超限或非法输出会暂停模块并释放输出。

导出 `memory` 和以下无参函数（返回线性内存偏移 `u32`，全部小端）：

| 导出函数 | 返回内容 |
| --- | --- |
| `psvrp_metadata()` | NUL 结尾的 UTF-8 JSON（含 `\0` ≤ 8192 字节） |
| `psvrp_frame()` | 固定输入区地址（每帧写入 `1528 + 32 × 输入端口数` 字节） |
| `psvrp_process()` | 处理当前帧并返回输出数组地址（`32 × 输出端口数` 字节） |
| `psvrp_settings()` | 声明了设置时必需，返回独立的设置区地址。新版 SDK 自动导出 |

### 声明设置

在模块 JSON 添加可选的 `settings` 数组（最多 32 项），面板就会显示「设置」按钮。例如

```json
"settings": [
  {"id":"reverse","name":"反向","type":"bool","default":false},
  {"id":"steps","name":"步数","type":"int","min":1,"max":10,"default":3},
  {"id":"gain","name":"增益","type":"float","min":0.1,"max":2,"default":1.0}
]
```

按声明顺序读取 `frame.settings[0]` 等 `f32` 值。布尔值用 0 和 1，滑条包含两端，整数范围限定在 ±16777216 内。设置用唯一的 `id` 保存，修改名称不影响已存值。应用后重新初始化模块。旧版无设置模块仍兼容。

### 可选的设置页布局

只声明 `settings` 就能生成开关和滑条。需要并排显示多个开关时，给模块增加 `ui` 字段。下面把两个开关放在左右两列，滑条仍按原顺序自动显示。

```json
{
  "settings": [
    {"id":"left_reverse","name":"左手反向","type":"bool","default":false},
    {"id":"right_reverse","name":"右手反向","type":"bool","default":false},
    {"id":"gain","name":"增益","type":"float","min":0.1,"max":2,"default":1.0}
  ],
  "ui": {
    "hint":"分别设置左右手方向。",
    "grid":{
      "columns":["左手","右手"],
      "labels":["正向","反向"],
      "rows":[{"name":"方向","ids":["left_reverse","right_reverse"]}]
    }
  }
}
```

`hint` 和 `grid` 都可以省略。表格支持 1 至 3 列，每行按列顺序引用已声明的布尔设置，同一 ID 只能出现一次。`labels` 分别代表关和开。未放进表格的设置按声明顺序排在下面。布局不改变 Wasm 的设置序号。面板只渲染文本和内置控件，不加载模块提供的 HTML、脚本或外部页面。

### JSON 声明

```json
{
  "api": 2,
  "id": "demo.relay",
  "name": "手掌位姿示例",
  "inputs": [{"id": "hold", "name": "按住跟踪", "kind": "button"}],
  "outputs": [
    {"id": "active", "name": "跟踪中", "kind": "button"},
    {"id": "palm", "name": "右手掌", "kind": "pose"}
  ]
}
```

- `inputs` 可选（0–12 个），`outputs` 必填（1–12 个），不接受额外字段。
- `id`：1–48 字节 `[a-z0-9._-]`（`psvrp.` 前缀保留）；`name`：非空白 UTF-8 ≤ 96 字节。

### 输入帧（`1528 + 32 × inputs` 字节）

| 偏移 | 类型 | 字段 |
| ---: | --- | --- |
| 0 | `u64` | `pose_id` |
| 8 | `u64` | `sample_ns`（头显单调时钟，纳秒） |
| 16 | `[f32; 8]` | 头部位置 `xyz`、朝向四元数 `xyzw`、瞳距（米） |
| 48 | `u32` | `flags`（位 `0` 为 1 时先重置状态再处理） |
| 52 | `u32` | 保留（`0`） |
| 56 / 792 | 各 736 字节 | 左手 / 右手 `Hand`（`valid: u32`、`strength: f32`、`joints: [[f32; 7]; 26]`） |
| 1528 | `32 × N` | `inputs` 端口值（SDK 预留 12 槽，完整 `Frame` 为 2040 字节） |
| 1912 | `[f32; 32]` | 新版 SDK 的设置区。核心按声明的项数写入，兼容原有的 16 槽模块 |

首帧、时间戳不递增或间隔 > 95 ms 时置重置位；双手均无效时直接释放全部输出并准备重置。

### 端口值（每项 32 字节：`active: u32` + `values: [f32; 7]`）

`active = 0` 时所有分量必须为 `0`（`Output::OFF`）；`active = 1` 时所有分量有限，未用填 `0`：

| `kind` | 有效分量（自 `values[0]`） | SDK 构造 |
| --- | --- | --- |
| `button` | 按下为 `1`，松开用 `OFF` | `Output::button(pressed)` |
| `trigger` | 单值 `0..=1` | `Output::trigger(v)` |
| `joystick` | `x`, `y` ∈ `−1..=1` | `Output::joystick(x, y)` |
| `trackpad` | `x`, `y` ∈ `−1..=1`，`touch` 为 `0`/`1` | `Output::trackpad(x, y, touch)` |
| `pose` | 绝对位置 `xyz`（米，\|v\| ≤ 1000）+ 四元数 `xyzw`（模长平方 `0.98..=1.02`） | `Output::pose(xyz_xyzw)` |

宿主和模块统一使用 Wasm ABI v2。源码见 [gestures.rs](../../pc/core/src/gestures.rs) 与 [routing.rs](../../pc/core/src/gestures/routing.rs)。
