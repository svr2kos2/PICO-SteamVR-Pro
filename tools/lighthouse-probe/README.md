# Lighthouse 透明代理对照与诊断工具

PSVRP 启动个人 SteamVR 环境时自动加载 Lighthouse 代理（私有实例不加载）。常规使用见[空间对齐](../../docs/alignment.md)和[手柄自动融合](../../docs/streaming.md#手柄自动融合)。

本文只覆盖**独立诊断代理和探针工具**的使用。

## 离线验证虚拟手柄绑定合并

用 Node.js 24.2 以上版本运行，输出到一个新目录。以同一游戏的原始 Index 绑定为底稿，可传左手、右手或双手保存的绑定文件。

```powershell
node .\tools\lighthouse-probe\fusion-bindings.mjs .\target\binding-preview .\fusion_profile.json .\index.json .\actions.json .\left.json .\right.json
```

工具生成一份 `fusion_profile.json` 和它引用的 `fusion_game.json`，不会选择、上传或覆盖游戏绑定。每次都用原始 Index 文件作底稿。测试只合并手势输入，保留原有位姿、骨骼、摇杆和按键。游戏捏合使用独立于仪表盘的原始输入。手掌摇杆保留自己的输入路径，组合键暂不支持。游戏自带绑定和个人绑定可能优先于驱动默认绑定，生成文件不能证明游戏已经采用它。

## 加载诊断代理

先关闭「空间对齐」「手柄自动融合」「使用私有 SteamVR 实例」，退出 PSVRP 和 SteamVR，运行 `.\build.ps1` 后执行：

```powershell
$module = (Resolve-Path .\target\native\psvrp_lighthouse).Path
$app = [Diagnostics.ProcessStartInfo]::new((Resolve-Path .\dist\PSVRP.exe).Path)
$app.UseShellExecute = $false
$app.Environment['PSVRP_LIGHTHOUSE_PROXY'] = $module
[void][Diagnostics.Process]::Start($app)
```

测试完退出再直接打开 `dist\PSVRP.exe` 即可恢复正式代理。请勿将代理全局注册到 OpenVR。

**日志确认**：查 `%LOCALAPPDATA%\PSVRP-Pro\steamvr\run-*\logs\vrserver.txt`，应依次出现：

- 内置 Lighthouse 被跳过
- `PSVRP proxy: installed lighthouse provider ready`
- 一次 `liblh session started (live USB)`
- 退出时 `PSVRP proxy: backend stopped`

*(注：遇到驱动冲突、安全模式或强制头显时核心会自动跳过代理并保留基础串流。)*

## 枚举与动作对照工具

先跑 `.\native\build-driver.ps1` 缓存 OpenVR SDK，再编译工具：

```powershell
.\tools\lighthouse-probe\build.ps1
.\tools\lighthouse-probe\target\lighthouse-probe.exe --seconds 5
.\tools\lighthouse-probe\target\knuckles-actions.exe --actions --seconds 10
```

- 按 `serial` 跨会话比对设备类（`1` 头显 / `2` 手柄 / `3` Tracker / `4` 基站）、左右角色、型号与输入配置。
- 关闭 Dashboard 后观察 `knuckles-actions.exe` 的 `action` 行确认扳机、摇杆、A 键响应。
- 单独测震动时追加 `--haptic LHR-XXXXXXXX`（仅发送一次 60 ms 短脉冲）。

## OpenHouse 独立房间环境变量

个人环境识别到 OpenHouse 时，[lighthouse.rs](../../pc/core/src/steamvr/lighthouse.rs) 为本次 `vrserver` 进程树注入：

| 变量 | 作用 |
| --- | --- |
| `LH_ROOM_MAP` | `%LOCALAPPDATA%\PSVRP-Pro\steamvr\openhouse\roommap.json` |
| `LH_HOST_FRAME=openhouse` | 使用 OpenHouse 自身坐标系 |
| `LH_STEAM_DB=-`、`LH_REFERENCE_DB` | 隔离 SteamVR 房间数据库读写，指向同目录 `lighthousedb.json` |
| `PSVRP_OPENHOUSE_ROOM=1` | 标记本次为独立房间会话 |

OpenHouse 1.0.5 使用窄字符接口读路径，核心在含非 ASCII 或路径过长时自动转 Windows 短路径。

## 虚拟原点与接管

仅用于**独立诊断**（正式连接、手动校准和保存锚点都不会调用虚拟原点）：

1. 关闭面板「空间对齐」并退出 PSVRP/SteamVR。
2. 在上方 `$app.Environment` 里额外加入两行（保留 `PSVRP_LIGHTHOUSE_PROXY`）后启动：

```powershell
$app.Environment['PSVRP_ALIGNMENT_PROBE'] = '1'
$app.Environment['PSVRP_ALIGNMENT_ORIGIN'] = '1'
```

3. 从头显连接并保持追踪有效，运行只读探针（工具向代理按需注册临时 `TrackingReference` `PSVRP-LH-ORIGIN-1`，做 0.5 m 位移与复位校验，结束自动断开）：

```powershell
$server = (Get-Process vrserver -ErrorAction Stop).Id
.\tools\lighthouse-probe\target\origin-probe.exe --pid $server            # 已开外部校准工具
.\tools\lighthouse-probe\target\origin-probe.exe --pid $server --baseline # 无外部偏移基线
```

4. 另可用只读静止设备诊断 `alignment-probe.exe`（需至少一只静止手柄/Tracker，约 0.6 s 采样 17 帧）：

```powershell
.\tools\lighthouse-probe\target\alignment-probe.exe --pid $server
```

**外部偏移监控**：正式会话下 `alignment-agent.exe` 按 100 ms（精校 50 ms）读取上游基站位姿与 SteamVR 站姿，反推外部变换 `E = S⁻¹ × B × P⁻¹ × A⁻¹`（平移 > 1 mm 或转角 > 0.05° 视为存在外部变换，连续两轮触发撤销/暂停）。

## 回归测试

```powershell
.\native\build-driver.ps1 -Offline
.\tools\lighthouse-probe\build.ps1
```

对应测试：[lighthouse_proxy.cpp](../../native/tests/lighthouse_proxy.cpp)、[lighthouse_alignment.cpp](../../native/tests/lighthouse_alignment.cpp)、[alignment_session.cpp](../../native/tests/alignment_session.cpp)。

已验证环境：Windows x64、SteamVR `2.19.7`、OpenHouse `1.0.5`（Index 手柄、VIVE Tracker 3.0、Valve 2.0 基站透传及 Space Calibrator 虚拟原点读回均正常，原 OpenVR 注册与驱动文件哈希不变）。Valve 原版 Lighthouse 驱动和独立注册的 OpenHouse 尚未实测。
