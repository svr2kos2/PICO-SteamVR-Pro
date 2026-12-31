# Lighthouse 透明代理对照

## 启动代理

PSVRP 启动个人 SteamVR 环境时会自动加载 Lighthouse 代理，关闭「空间对齐」和「手柄自动融合」也会保留代理。私有 SteamVR 实例不加载。设备透传已实测 Windows x64 上安装在 SteamVR `drivers/lighthouse` 的 OpenHouse 1.0.5。Valve 原版和独立注册的 OpenHouse 尚未实测。日常使用见[空间对齐](../../docs/alignment.md)和[手柄自动融合](../../docs/streaming.md#手柄自动融合)。

以下实验使用单独指定的诊断代理。请先关闭「空间对齐」「手柄自动融合」和「使用私有 SteamVR 实例」，从托盘退出已有的 PSVRP 和 SteamVR。在仓库根目录用 PowerShell 7.3+ 运行 `./build.ps1` 生成桌面版与测试模块。执行以下命令，然后从头显连接。只有关闭手柄融合时才会采用指定的诊断模块，诊断会话不启用正式对齐助手和偏移命令通道。

```powershell
$module = (Resolve-Path .\target\native\psvrp_lighthouse).Path
$app = [Diagnostics.ProcessStartInfo]::new((Resolve-Path .\dist\PSVRP.exe).Path)
$app.UseShellExecute = $false
$app.Environment['PSVRP_LIGHTHOUSE_PROXY'] = $module
[void][Diagnostics.Process]::Start($app)
```

测试完从托盘退出 PSVRP。下次直接运行 `dist\PSVRP.exe` 即恢复正式代理。勿将代理全局注册到 OpenVR。模块是本机原生代码，只使用自己构建并信任的目录。

## 如何确认单次加载

核心只改本次启动的外部驱动列表。代理随附的默认设置在这次启动中关闭内置 Lighthouse，用户的显式设置优先。遇到显式启停、安全模式阻止、强制头显、已注册的其他 Lighthouse 或 OpenHouse，以及缺失的模块文件时，核心跳过代理，使用原有驱动列表。进入代理后还要核对 SteamVR 设置、驱动管理器和模块加载状态。无法确认独占时拒绝初始化，保持基础串流，结束后可直接启动普通会话。

在 `%LOCALAPPDATA%\PSVRP-Pro\steamvr\run-*\logs\vrserver.txt` 检查本次运行。应出现内置 Lighthouse 被跳过、`PSVRP proxy: installed lighthouse provider ready` 和一次 `liblh session started (live USB)`。看到代理 DLL 和用户的定位 DLL 同时存在是正常的。正常结束应出现 `PSVRP proxy: backend stopped`。

## 对照工具

运行 `native\build-driver.ps1` 已缓存所需 OpenVR SDK。再运行 `tools\lighthouse-probe\build.ps1` 编译对照工具。下列两个程序都以 `VRApplication_Background` 接入已经启动的 SteamVR，无需安装应用清单。请先关闭 Dashboard 再观察应用输入，菜单占用输入时动作可能未激活。

在需要对照的两次会话分别运行以下命令，保持手柄和 Tracker 的开关状态一致。输出为每行一个 JSON 对象，会包含设备序列号，公开日志前请脱敏。

```powershell
& .\tools\lighthouse-probe\target\lighthouse-probe.exe --seconds 5
& .\tools\lighthouse-probe\target\knuckles-actions.exe --actions --seconds 10
```

- `device` 输出首次枚举和状态变化。跨会话比较请按 `serial` 配对，`id` 可随枚举顺序变化。`class` 的 1、2、3、4 分别表示头显、手柄、Tracker、定位基站。`role` 的 1、2 表示左手、右手，`hint` 来自驱动。Tracker 的 `configured_role` 来自 SteamVR 保存的角色设置。
- `event` 和 `legacy` 记录事件和旧版手柄状态。检查 SteamVR Input 请看第二个程序的 `action`。按压扳机、拨动摇杆、按下并松开 A，核对 `active`、`serial`、`id` 和 `x`、`y` 的变化。它只验证本程序的绑定，游戏内绑定需要另测。
- 两条命令均不请求震动。需要单独验证时，在第二条命令末尾显式追加 `--haptic LHR-XXXXXXXX`，替换为要测试的实体 Index 序列号。仅在唯一的已连接手柄与动作来源和左右手角色均匹配时，请求一次 60 毫秒的短脉冲。`submitted` 仅表示 SteamVR 接受了请求，仍须核对对应手柄是否实际震动。

## OpenHouse 实测

下列结果来自旧版的直连与代理对照。SteamVR 2.19.7，OpenHouse 1.0.5，静音回环模拟头显，接收器和定位设备为实物。直连和代理分别启动，单次会话都只有一个 USB 定位后端。

- 左手 Index 和胸部角色的 VIVE Tracker 3.0 均报告有效位姿。另一台设备为 Valve 2.0 基站。按序列号匹配后，设备类、角色、型号、渲染模型、注册类型及输入配置相同。基站与 Tracker 的枚举顺序发生过变化。基站自身的位姿在两次对照快照中均未标为有效。
- 测试应用收到来自实体左手 Index 的扳机全行程、二维摇杆和两次 A 键按下与松开。使用者确认左手收到指定短震动。代理没有施加死区或回中修正。
- OpenHouse Overlay 和基站管理进程运行，Overlay 连接到本次 vrserver 的本地遥测端口。未执行设备配对或修改管理设置。
- 模块路径无效时正常直连。停用代理后同一手柄和 Tracker 可以再次注册。测试前后 OpenVR 注册文件、定位驱动清单、安装的 DLL 和原厂备份哈希一致。SteamVR 仍正常写入个人设置。

## 虚拟原点与接管

在个人 SteamVR 环境识别到 OpenHouse 后，[核心](../../pc/core/src/steamvr/lighthouse.rs)会为本次 SteamVR 进程树配置 [PSVRP 独立房间](../../docs/alignment.md#openhouse-独立房间)。关闭对齐、使用诊断代理或因驱动冲突跳过代理时仍使用同一份独立地图。原版 Lighthouse 不设置这些覆盖项。

| 会话变量 | 作用 |
| --- | --- |
| `LH_ROOM_MAP` | 指向 `%LOCALAPPDATA%\PSVRP-Pro\steamvr\openhouse\roommap.json`。OpenHouse 在同一目录保存 `hostframe.json`，两份文件跨会话保留。 |
| `LH_HOST_FRAME=openhouse` | 采用 OpenHouse 自身的房间坐标系。 |
| `LH_STEAM_DB=-`、`LH_REFERENCE_DB` | 关闭 SteamVR 地图导入导出，把备用参考路径指向同一独立目录内的 `lighthousedb.json`。保留原有 SteamVR 设备设置和 IMU 缓存路径。 |
| `PSVRP_OPENHOUSE_ROOM=1` | 让代理识别本次独立房间会话。 |

OpenHouse 1.0.5 用窄字符接口读取地图路径。目录含非 ASCII 字符或过长时，核心尝试使用 Windows 短路径。无法取得可用路径时取消启动，避免误用其他地图。

正式串流以[本次连接的当前变换](../../docs/alignment.md#校准来源)为准。检测到外部变换时暂停本地校准，否则按可用锚点恢复。手动校准的结果优先于自动恢复，直到断线、关闭空间对齐或检测到定位参考重置。使用 OpenHouse 时请在独立地图下完成外部校准。

### 独立虚拟原点诊断

**虚拟原点只用于独立诊断。** 连接、手动校准和保存锚点都不会调用它。原点探针需要有效的头显追踪，无需手柄、Tracker 或已知房间编号。测试外部偏移时，保持校准工具运行，确保新接入的 Lighthouse 定位参考点也能收到相同偏移。只向现有手柄下发偏移的工具无法通过此探针读取。

`alignment-agent.exe` 的 `origin` 指令与 `origin-probe.exe` 复用[同一读取逻辑](origin_probe.h)。助手只在未接管时执行该指令。

1. 代理按需注册一个 `TrackingReference`，序列号为 `PSVRP-LH-ORIGIN-1`，追踪系统为 `lighthouse`，在 Lighthouse 原点输出单位位姿。
2. 令 `S` 为 OpenVR 的 Raw 到 Standing 变换，`B` 为虚拟点的 Standing 位姿。先用独立头显样本核对 `S × HMD上游 ≈ HMD站姿`，再等待校准工具对新设备施加稳定偏移。由 `P_from_L = S⁻¹ × B` 得到 Lighthouse 到 PICO 的变换，采用列向量、米和行优先的 3 × 4 矩阵。
3. 将虚拟点沿局部 X 轴移出 0.5 米再移回。位移和复位的拒绝阈值为 0.5 毫米、0.03°。默认探测还会拒绝与单位变换无法区分的结果，测量无偏移基线时使用 `--baseline`。
4. 请求结束或工具退出后，代理发出断开且无效的位姿，停止更新。正常返回前助手会确认已断开。[OpenVR 驱动接口](https://github.com/ValveSoftware/openvr/blob/master/headers/openvr_driver.h)没有主动注销操作。同一会话再次请求时复用设备，保留驱动对象直到 SteamVR 清理。

### 基站记录与接管

`status` 和 `origin` 的 `stations` 列表记录当前已连接、上游位姿有效的基站。每项包括驱动提供的 `serial` 及校准前 Lighthouse 坐标中的 `pose = worldFromDriver × body × driverFromHead`。虚拟点绕过实体位姿快照，也不参与接管。

诊断字段 `station_states` 按序列号列出已注册的 Lighthouse 基站，包括断开和没有有效位姿的设备。`connected` 是连接状态，`valid` 对应是否取得有效的上游位姿。`standing` 是可选的 SteamVR 站姿读数，仅用于查看。核心按当前 Lighthouse 房间筛选状态表和计数。离线或缺少有效驱动位姿时，面板不显示不确定度。

- **OpenHouse 独立房间**使用驱动的房间编号。助手从 `Local\openhouse-room` 读取 `openhouse_bases`，提供房间成员、原点标记和位置不确定度，不读取 SteamVR 房间数据库。地图列表可能包括 SteamVR 尚未注册的基站。`visible` 表示本次会话见过，`origin` 标记原点站，`uncertainty_mm` 是位置估计标准差 σ（毫米），原点按定义为 0，尚未定位时为 `null`。读取需匹配本次 vrserver 的进程号、稳定的写入序号和最近 1.5 秒内的心跳。这是数据有效期，无需等满该时长。缺少映射或校验失败时返回空列表。原点标记和不确定度不能代替有效驱动位姿。
- **原版 Lighthouse**可读取 `lighthouse/lighthousedb.json` 以识别房间、房间成员和原点。数据库坐标仅供历史展示。房间编号已知但缺少对应地图时，只列出驱动当前上报或已连接的基站。

OpenHouse 在基站位置或状态改变时才发布新位姿。只要本次代理会话有效、基站仍连接且最后一次上报有效，就保留这条静态记录。基站断开或位姿无效时跳过。驱动未更新位姿时，基站的物理移动可能无法检出。

添加、绑定或更新锚点至少需要一台实体基站上报有效的驱动位姿。核心用当前完整变换将有效上游位姿转换到锚点空间，按序列号记录每台基站的位置和朝向，并保存校准中心。旧档案中的有效驱动位姿由电脑在内存中转换，详见[档案版本](../../docs/alignment.md#档案版本)。

首次恢复至少需要一台共同基站。核心按序列号匹配所有有效共同基站，[等权求解校准中心与完整三维旋转](../../docs/alignment.md#多基站联合求解)。运行期间，新上线的共同基站也能参与求解，暂时丢站时保留已有对齐。两台及以上共同基站才能两两核对[基站相对布局](../../docs/alignment.md#基站相对布局)。数据库坐标不参与恢复、比对或精度判断。

### 正式接管

应用校准需要已确认的房间和至少一只已连接的实体 Lighthouse 手柄或 Tracker。单靠基站不能启动接管。基站或可见锚点之间的偏差只触发提醒，不会撤销对齐。[助手](session.h)核对房间、设备编号与序列号，确认对齐许可并续租。定位设备或房间身份改变、许可撤销或租约到期会撤销变换。

从锚点自动恢复不要求设备静止，也不用设备运动轨迹验证变换。[手动多点校准](../../docs/alignment.md#手动多点校准)时，需要放稳至少一只已定位的实体手柄或 Tracker。没有锚点或未授予头显空间数据权限时仍可校准。

助手返回的 `targets` 和 `head` 用于核对位姿。设备的 `pose` 来自代理原始槽，`display` 为去除 Standing 的 SteamVR 实际位姿。只有头显与设备都在有效追踪且上游样本不超过 48 毫秒时才提供设备位姿。若无法核对 Standing 或头显参考，助手省略 `display`，核心暂停采样。

代理按助手的监测请求重发仍有效的实体基站，不增加上游序号。常规轮询间隔 100 ms，精校期间 50 ms。助手用头显核对 Standing，在同一轮读取基站上游位姿 P 和 SteamVR 站姿 B。总变换 T = S⁻¹ × B × P⁻¹，其中 S 是 Raw 到 Standing 的变换。扣除代理已确认且包含调平的本地变换 A，得到外部变换 E = T × A⁻¹。未接管时 A 为单位变换。站点集合变化、代理正在换矩阵或各站结果不一致时不确认新值。

平移不超过 1 mm 且转角不超过 0.05° 视作单位变换。连续两轮非单位结果会撤销本地对齐，停止精校。连续两轮单位结果才解除暂停。各站与连续两轮结果须在 2 mm、0.08° 内一致才可保存。失去回读时不把缺失当作零偏移。手动校准前仍核对实体设备的 `display`，避免给单独带有偏移的设备叠加变换。

融合只用 E × A 评估实体手柄和掌心的距离，实体位姿仍由外部驱动施加 E。光学手掌提交前左乘 E⁻¹，抵消下游对同一设备的变换。监测独立于本地对齐许可，停止心跳后过期。此方法要求各设备共享同一刚体变换。

助手的 `manual <serial>` 指令按状态查询续租，同时让 [SteamVR 准星](manual_marker.h) 跟随所选设备原点。校准期间仅锁定所选实体手柄，另一侧的融合不受影响。助手的 `apply` 指令更新驱动偏移，普通 `status`、重置、失去追踪及退出会移除准星。准星不接收输入。手动应用拟合或取消后自动恢复融合。

### OpenHouse 调平补偿

独立房间的[代理](../../native/lighthouse-proxy/correction.h)只在原点基站身份明确且上游位姿有效时，以该站为参考补偿地图整体调平。参考位姿与接管命令配套，计算使用上游原始位姿，绕参考点修正倾斜，不把基站的位置漂移当作全房间平移。其他共同基站参与联合求解和布局比对，不接替原点站持续调平。

接管仍然有效时，若原点站离线或失去有效位姿，助手保留最后生效的变换。原点站恢复后，核心重新下发参考位姿并继续补偿。首次接管时未取得有效原点站，只应用基础对齐。

运行中重新求解时，[核心](../../pc/core/src/alignment/recovery.rs)从代理实际使用的变换中分离出已经累积的调平补偿，把当前原始基站位姿放到同一个调平后的坐标系，再对全部共同基站联合求解。下发新解时只组合一次补偿，并用配套的原点站原始位姿作为后续调平基准。

### 基站位姿转发

助手分别记录手柄及 Tracker 的设备编号和可参与接管的实体基站编号。只有基站已连接、身份已确认且上游位姿有效时，助手才会将它加入。虚拟原点、只有数据库记录或尚无有效位姿的基站均不加入。

[代理](../../native/lighthouse-proxy/bridge.h)先保存上游原始位姿，再将校准变换左乘到目标设备的 `worldFromDriver`，发给 SteamVR。手柄、Tracker 和实体基站共用同一变换。基站原始快照不受影响，保存锚点、比对布局和换算坐标系仍使用校准前的坐标。

静态基站可能只在位置或状态改变时上报一次。接管开始、变换改变或基站上下线时，代理按最新状态向 SteamVR 补发受影响且仍有效的基站位姿。撤销时按原始坐标补发。断开或失去定位的通知照常转发，不用缓存的旧位姿让基站重新上线。

### 独立复验

在仓库根目录运行以下命令。首次构建请去掉 `-Offline` 以下载所需 SDK。离线测试和工具构建均不启动 SteamVR。

```powershell
.\native\build-driver.ps1 -Offline
.\tools\lighthouse-probe\build.ps1
```

回归测试覆盖[虚拟点注册与断开、基站位姿补发和撤销](../../native/tests/lighthouse_proxy.cpp)、[已知位移和缩放检查](../../native/tests/lighthouse_alignment.cpp)、[无实体设备的原点读取、设备身份、原点丢失时保持变换和许可超时](../../native/tests/alignment_session.cpp)。

要独立复验虚拟原点，先关闭面板中的「空间对齐」，退出 PSVRP 和 SteamVR。使用上文「启动代理」中的个人 SteamVR 环境和 `$app`，在调用 `Start($app)` **之前**加入以下两行，保留 `PSVRP_LIGHTHOUSE_PROXY`。这只为此次启动开启位姿快照和临时原点。来自同一 Windows 会话且有权限的进程可以读取快照。

```powershell
$app.Environment['PSVRP_ALIGNMENT_PROBE'] = '1'
$app.Environment['PSVRP_ALIGNMENT_ORIGIN'] = '1'
```

从头显连接并保持追踪有效。确认只有一个 vrserver。测试非单位偏移时，保持校准工具运行直到探测结束。以下两条探测命令按当前状态二选一。诊断工具只输出观察值和检查结果，不保存锚点，也不修改校准档案。日志可能包含房间位姿。

```powershell
$server = (Get-Process vrserver -ErrorAction Stop).Id
$origin = '.\tools\lighthouse-probe\target\origin-probe.exe'
# 外部校准已生效
& $origin --pid $server
# 仅在没有外部偏移时，将上一条命令换为下面这条
# & $origin --pid $server --baseline
```

正常结束应看到 `after` 行中 `connected=0` 和 `valid=0`。同一会话重复运行可检查设备编号是否复用。

**独立诊断 `alignment-probe.exe` 仍要求静止。** 请至少连接一只实体手柄或 Tracker，放稳头显和已连接的定位设备，再执行下面的只读命令。它在约 0.6 秒内采集 17 帧，检查设备是否保持静止，用中间一帧估算上游位姿与 SteamVR 位姿之间的未知偏移。这项诊断不参与添加锚点或正式接管。

```powershell
& .\tools\lighthouse-probe\target\alignment-probe.exe --pid $server
```

### 虚拟原点实测记录

SteamVR 2.19.7、OpenHouse 1.0.5 和已安装的 Space Calibrator（Steam build 18832234）。使用静音回环模拟轻微移动的 PSVRP 头显，未开启实体手柄或 Tracker。头显持续微动用于触发[校准工具的设备扫描](https://github.com/hyblocker/OpenVR-SpaceCalibrator/blob/v1.5.1/src/overlay/Calibration.cpp#L402-L419)。

- 无外部偏移时读回单位矩阵。分别在 Space Calibrator 启动前后注册虚拟原点，均读到相同校准。先启动应用的两次实验，最初均为单位矩阵，分别在第 156 毫秒和第 1078 毫秒才读到校准值。
- 采集结束后单独对照静态档案，平移差小于 0.001 毫米，旋转矩阵各元素差小于 0.000001。此处验证数值传递，实际空间对齐精度需另测。
- 同一会话连续采集三次，只发生一次设备注册。每次结束后查询到已断开且位姿无效，异常结束采集进程也会断开。仅给虚拟设备临时施加 1.1 倍缩放时，读到 0.55 米并拒绝输出，撤销后回到单位阵。
