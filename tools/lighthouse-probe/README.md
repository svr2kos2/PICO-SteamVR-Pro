# Lighthouse 透明代理对照

## 启动代理

本实验只验证设备透传。默认关闭，不包含手柄融合、空间校准或偏移。已实测 Windows x64 上的 OpenHouse 1.0.5，安装位置为 SteamVR 的 `drivers/lighthouse`。Valve 原版和独立注册的 OpenHouse 尚未实测。

使用 PowerShell 7.3+。先从托盘退出已有的 PSVRP 和 SteamVR。在仓库根目录运行 `./build.ps1` 生成桌面版与单独的测试模块。直接启动桌面版可测直连。要测试代理，请保持「设置 → 使用私有 SteamVR 实例」关闭，执行以下命令，然后从头显连接。

```powershell
$module = (Resolve-Path .\target\native\psvrp_lighthouse).Path
$app = [Diagnostics.ProcessStartInfo]::new((Resolve-Path .\dist\PSVRP.exe).Path)
$app.UseShellExecute = $false
$app.Environment['PSVRP_LIGHTHOUSE_PROXY'] = $module
[void][Diagnostics.Process]::Start($app)
```

测试完从托盘退出 PSVRP。下次直接运行 `dist\PSVRP.exe` 即恢复直连。勿将代理全局注册到 OpenVR。模块是本机原生代码，只使用自己构建并信任的目录。

## 如何确认单次加载

核心只改本次启动的外部驱动列表。代理随附的默认设置在这次启动中关闭内置 Lighthouse，用户的显式设置优先。遇到显式启停、安全模式阻止、强制头显、已注册的其他 Lighthouse 或 OpenHouse，以及缺失的模块文件时，核心跳过代理，使用原有驱动列表。进入代理后还要核对 SteamVR 设置、驱动管理器和模块加载状态。无法确认独占时拒绝初始化，保持基础串流，结束后可直接启动普通会话。

在 `%LOCALAPPDATA%\PSVRP-Pro\steamvr\run-*\logs\vrserver.txt` 检查本次运行。应出现内置 Lighthouse 被跳过、`PSVRP proxy: installed lighthouse provider ready` 和一次 `liblh session started (live USB)`。看到代理 DLL 和用户的定位 DLL 同时存在是正常的。正常结束应出现 `PSVRP proxy: backend stopped`。

## 对照工具

先在仓库根目录运行 `native\build-scene.ps1` 缓存 OpenVR SDK，再运行 `tools\lighthouse-probe\build.ps1`。脚本只编译。两个程序都以 `VRApplication_Background` 接入已经启动的 SteamVR，无需安装应用清单。请先关闭 Dashboard 再观察应用输入，菜单占用输入时动作可能未激活。

在直连、代理两次会话分别运行以下命令，保持手柄和 Tracker 的开关状态一致。输出为每行一个 JSON 对象，会包含设备序列号，公开日志前请脱敏。

```powershell
& .\tools\lighthouse-probe\target\lighthouse-probe.exe --seconds 5
& .\tools\lighthouse-probe\target\knuckles-actions.exe --actions --seconds 10
```

- `device` 输出首次枚举和状态变化。跨会话比较请按 `serial` 配对，`id` 可随枚举顺序变化。`class` 的 1、2、3、4 分别表示头显、手柄、Tracker、定位基站。`role` 的 1、2 表示左手、右手，`hint` 来自驱动。Tracker 的 `configured_role` 来自 SteamVR 保存的角色设置。
- `event` 和 `legacy` 记录事件和旧版手柄状态。检查 SteamVR Input 请看第二个程序的 `action`。按压扳机、拨动摇杆、按下并松开 A，核对 `active`、`serial`、`id` 和 `x`、`y` 的变化。它只验证本程序的绑定，游戏内绑定需要另测。
- 两条命令均不请求震动。需要单独验证时，在第二条命令末尾显式追加 `--haptic LHR-XXXXXXXX`，替换为要测试的实体 Index 序列号。仅在唯一的已连接手柄与动作来源和左右手角色均匹配时，请求一次 60 毫秒的短脉冲。`submitted` 仅表示 SteamVR 接受了请求，仍须核对对应手柄是否实际震动。

## OpenHouse 实测

SteamVR 2.19.7，OpenHouse 1.0.5，静音回环模拟头显，接收器和定位设备为实物。直连和代理分别启动，单次会话都只有一个 USB 定位后端。

- 左手 Index 和胸部角色的 VIVE Tracker 3.0 均报告有效位姿。另一台设备为 Valve 2.0 基站。按序列号匹配后，设备类、角色、型号、渲染模型、注册类型及输入配置相同。基站与 Tracker 的枚举顺序发生过变化。基站自身的位姿在两次对照快照中均未标为有效。
- 测试应用收到来自实体左手 Index 的扳机全行程、二维摇杆和两次 A 键按下与松开。使用者确认左手收到指定短震动。代理没有施加死区或回中修正。
- OpenHouse Overlay 和基站管理进程运行，Overlay 连接到本次 vrserver 的本地遥测端口。未执行设备配对或修改管理设置。
- 模块路径无效时正常直连。停用代理后同一手柄和 Tracker 可以再次注册。测试前后 OpenVR 注册文件、定位驱动清单、安装的 DLL 和原厂备份哈希一致。SteamVR 仍正常写入个人设置。
