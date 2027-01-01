# 手势模块

PC 核心把头姿、双手关节和模块输入交给无导入的 Wasm 模块，用户在「输入」页把模块输出绑定到 SteamVR 设备、PSVRP 功能或其他模块输入。模块拿不到原始视线、窗口句柄或 SteamVR 接口。

## 预装模块

三个预装模块默认启用，食指与中指模块同时独立处理左右手。停用模块会同时停用左右两手；只想关一侧时，清空该侧输出目标即可。

| 模块 / 类型 | 右手输出 | 左手输出 | 默认效果 |
| --- | --- | --- | --- |
| [食指捏合](index.rs) · `button` | `pinch` | `left_pinch` | 视线瞄准，捏合点击，捏住拖动 |
| 食指力度 · `trigger` | `strength` | `left_strength` | 连续捏合力度（默认未绑定） |
| [中指捏合](middle.rs) · `button` | `pinch` | `left_pinch` | 捏住期间锁定 Dashboard 光标 |
| 手掌摇杆 · `joystick` | `movement` | `left_movement` | Dashboard 连续滚动 / 游戏同侧摇杆 |
| [双指滑动](swipes.rs) · `button` | 无 | `down`、`up` | 左手双指掌心朝下下滑开菜单，朝上上滑关菜单（约 100 ms 脉冲） |

### 手掌摇杆规则

以中指捏合瞬间的掌心位置为中心、该刻头部水平朝向为前方：

- 向前/向下推 = `+Y`，向后/向上拉 = `−Y`，向右 = `+X`（径向死区 6 mm，8 cm 满量程，限制在单位圆内）。
- **虚拟手柄**默认将[左手摇杆](../../native/driver/resources/input/left_vrchat.json) `/input/psvrp_left_move` 绑到 VRChat `Move`，[右手摇杆](../../native/driver/resources/input/right_vrchat.json) `/input/psvrp_move` 绑到 `Rotate`。
- **融合手柄**在手追接管时驱动同侧 `/input/thumbstick`，实体接管时交还实体摇杆。

### 升级手势配置

配置保存为 v4（Wasm ABI 仍为 v2）。读取旧版配置时，若右手内置食指/中指输出仍绑定 `steamvr.right` 且左手对应项未配置、总数未超 96，会自动为左手补齐 `steamvr.left`，已有自定义或已解绑项均保留。所有 SteamVR 手势输出经私有 `PRT1` 传递，公开 `PHN1` 不受影响。

## 导入与绑定

1. 在「输入 → 导入模块」选 `.wasm` 文件（新导入默认停用且未绑定）。
2. 点输出右侧的目标标签勾选一个或多个兼容目标后点「应用」（「清空 → 应用」取消全部绑定）。
3. 启用模块。若提示设备配置变更，退出游戏后在「概览」停止并重启串流让 SteamVR 重新注册组件。

限制与规则：

- 最多保留 **8 个模块**（含 3 个预装），每个输出最多 **12 个目标**，SteamVR 设备输入源合计最多 **96 个**。
- 可选目标类型：
  - **SteamVR 设备**：`steamvr.hmd`、`steamvr.left`、`steamvr.right`（支持全部 5 种类型，具体游戏动作在 SteamVR Input 中绑）。
  - **PSVRP 功能**：`button` 可切换透视/麦克风静音或按次增减 10%；`trigger` 可连续调节透视不透明度、音量或亮度。多按钮按 OR 触发，多力度取最大值。
  - **模块输入**：`module:<模块 id>:<输入 id>`，须同类型、单来源、禁止循环依赖。
- 「恢复默认」会恢复预装模块及其默认绑定，并将已导入模块停用并清空绑定（不删文件）。

## 编译与试用示例

```powershell
rustup target add wasm32-unknown-unknown
.\modules\gestures\test.ps1
```

脚本运行单元测试并把 5 个模块编译到 `target/gestures/`：

- **手腕倾斜示例**（`example.wasm` / [example.rs](example.rs)）：把「右手垂直倾斜」绑到 `SteamVR · 右手` 并启用；右手拇指捏无名指，上下抬压指根输出 `joystick` Y 轴。
- **手掌位姿示例**（`relay.wasm` / [relay.rs](relay.rs)）：在「食指捏合 → 右手食指捏合」里额外勾选 `手掌位姿示例 · 按住跟踪` 并启用；捏住右手食指时会同时输出「跟踪中」与「右手掌」`pose`。

## 编写自定义模块

将 [sdk.rs](sdk.rs) 和你的 `.rs` 文件放同一目录，用 `sdk::export!` 声明模块，实现 `Gesture<N>` 的 `INITIAL` 与 `recognize`。独立编译（无需第三方依赖）：

```powershell
rustc --edition 2024 --target wasm32-unknown-unknown --crate-type cdylib -C panic=abort -C opt-level=3 -C strip=symbols example.rs -o example.wasm
```

## Wasm ABI v2

[宿主](../../pc/core/src/gestures/wasm.rs)加载无导入项、无 WASI 的 wasm32 二进制。上限：文件 **512 KiB**、线性内存 **4 MiB**、表 **1024 项**、初始化与每帧各 **100,000 fuel**。异常、超限或非法输出会暂停模块并释放输出。

导出 `memory` 和三个无参函数（返回线性内存偏移 `u32`，全部小端）：

| 导出函数 | 返回内容 |
| --- | --- |
| `psvrp_metadata()` | NUL 结尾的 UTF-8 JSON（含 `\0` ≤ 8192 字节） |
| `psvrp_frame()` | 固定输入区地址（每帧写入 `1528 + 32 × 输入端口数` 字节） |
| `psvrp_process()` | 处理当前帧并返回输出数组地址（`32 × 输出端口数` 字节） |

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
| 1528 | `32 × N` | `inputs` 端口值（SDK 预留 12 槽，完整 `Frame` 为 1912 字节） |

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

宿主兼容旧 ABI v1（固定 1528 字节输入、8 字节按钮/单轴输出），新模块统一使用 v2。源码见 [gestures.rs](../../pc/core/src/gestures.rs) 与 [routing.rs](../../pc/core/src/gestures/routing.rs)。
