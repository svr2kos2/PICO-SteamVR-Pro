# 手柄融合适配指南

融合代理位于 Lighthouse 驱动和 SteamVR 之间。手柄与裸手共用一个设备身份，交接、激光和输入释放按侧独立处理。面板提供「关闭」「自动识别」和本机可用的 Lighthouse 手柄预设。由其他驱动独立注册的设备需要另做接入。使用说明见[手柄自动融合](streaming.md#手柄自动融合)。

## 本机预设和自动学习

[核心](../pc/core/src/steamvr.rs)启动时读取当前 Windows 用户的 `%LOCALAPPDATA%\openvr\openvrpaths.vrpath`，扫描对应 SteamVR 运行时的 `drivers/*/resources/input/*.json`。型号名优先使用各驱动自带的中文、英文名称。只列出可识别点击和指针的 Lighthouse 控制器，过滤 Tracker、其他驱动和冲突声明。无需先配对手柄。安装或删除驱动后，重开面板刷新列表。

只保存 `controller_type` 或 `off`、`auto`。旧版开关关闭时沿用关闭，开启时沿用自动识别。指定型号后若资源消失，会显示不可用，不会改选其他型号。每次启动 SteamVR 都从当前安装目录重新检查预设并生成本次会话的布局。

只在个人 SteamVR 环境、启用手追且打开手柄自动融合时采集。无需修改 SteamVR、OpenHouse 安装文件或全局绑定。

1. [资源识别](../pc/core/src/steamvr/learn_assets.rs)读取个人配置 `lighthouse/*/config.json`，按序列号、型号、左右角色和渲染模型匹配本机 `drivers/*/resources/input/*.json`。只接受明确归属 Lighthouse 的控制器。轴、输入路径、震动声明来自输入配置，手柄握点和射线变换来自驱动目录或 SteamVR 公共目录下的模型。若左右手共用型号和模型，配对文件又未标明侧别，须等同一序列号的原驱动明确报告左右手。Dashboard 默认绑定给出主点击、指向姿态及可用的阈值。没有显式接管阈值的组件采用按类型设定的值，当前不根据用户动作学习死区。
2. 配对和资源足够时，首次启动直接使用预设，不需要学习。设备序列号只取自实际配对记录。预设未明确骨骼等级时，已确认的 Index 1.0 沿用 `Partial`，其余使用 `Estimated`。缺少可用的注册信息时保留原驱动注册。[观察器](../native/lighthouse-proxy/observation.h)只记录上游控制器的属性和组件声明，包括骨骼等级。等级、实际路径和轴类型以驱动声明为准。融合代理自行创建的组件不作为证据。
3. [核心](../pc/core/src/steamvr/learning.rs)在退出和启动时核对本机资源与记录。通过后，下次启动使用 `learned` 配置。会话内不更换已注册设备。驱动再次检查布局的序列号、侧别、组件类型、阈值和几何参数。
4. 需唯一匹配同侧设备、可识别的主点击、可用的模型与 Dashboard 资源。声明摇杆时需匹配两根轴。左右共用一份输入配置和 Dashboard 绑定，暂不混合不同型号族。缺少必要数据或无法生成会话资源时，不启用该学习配置。自动识别保留旧版 Index 适配作为资源不完整时的回退。指定型号时不会回退到其他型号。

学习缓存位于 `%LOCALAPPDATA%\PSVRP-Pro\steamvr\controller-learning-v1\`。每个序列号的 TSV 是原始注册记录，JSON 展示资源候选、注册声明、核对结果和原因。JSON 仅供查看，修改不会影响接管。缓存含设备标识和配置，不含按键记录、姿态轨迹或眼动数据。要重新学习，关闭 SteamVR 后删除该目录下对应序列号的文件。

## 各层负责什么

| 工作 | 入口 | 型号配置 |
| --- | --- | --- |
| 识别设备、定位本机输入配置与模型 | [Rust 注册表](../pc/core/src/steamvr/controllers.rs) | [Index 设备与资源](../pc/core/src/steamvr/controllers/index.rs) |
| 注册 SteamVR 设备、定义输入与几何参数 | [C++ 注册表](../native/include/controllers/registry.h) | [Index 输入与几何](../native/include/controllers/index.h) |
| 选择来源、切换激光、释放及重放输入 | [选择器](../native/lighthouse-proxy/fusion_selection.h)、[激光归属](../native/include/laser_focus.h)、[输入代理](../native/lighthouse-proxy/fusion_input.h) | 共用逻辑 |

## 为特殊型号添加内置配置

1. 在个人 SteamVR 配置的 `lighthouse/<设备目录>/config.json` 核对两侧的厂商、型号、渲染模型、角色和序列号格式。参照 `controllers/index.rs` 编写识别规则及资源路径，加入 Rust 的 `SUPPORTED`。测试样本使用合成序列号。
2. 在驱动侧新增 [Profile](../native/include/controllers/profile.h)，加入 C++ 的 `supported`。两个注册表使用同一 ID（1～31 个小写英文字母、数字、下划线或连字符）。Rust 和 C++ 对同一只手的序列号格式、控制器类型和模型名须保持一致。序列号可用 ASCII 字母、数字、连字符、下划线、点，最长 127 个字符。
3. 对照原驱动实际注册的路径和类型列出组件。接管阈值作用于绝对值，严格超过才生效。将主点击的按钮和模拟量标为 `Role::Trigger`，单独设置按下和释放阈值。仅给成对的双向轴标记 `StickX`、`StickY`。没有摇杆就省略这两个标记，没有震动就把 `haptic` 设为 `nullptr`。未声明的原生组件可能透传，无法保证跟随交接归零，须逐项核对。
4. 从设备的 `/pose/raw` 局部坐标系测量左右手握点和射线尖端。位移用米，尖端旋转按 X、Y、Z 顺序给出角度。测试平移、转腕和世界坐标变换，避免把手柄原点当握点。
5. 核对 [会话资源生成器](../pc/core/src/steamvr/fusion_profile.rs) 能读到原版输入配置、Dashboard 的主点击和射线路径、模型组件和透明网格挂点。特殊动作或模型结构需要额外适配。只在本次驱动副本中生成文件，保留游戏和用户绑定。更新面板支持列表与使用说明。

核心通过 `PSVRP_FUSION_LEFT`、`PSVRP_FUSION_RIGHT` 传递序列号，对应的 `*_PROFILE` 传递型号 ID。内置 ID 必须在两端注册。保留 ID `learned`，配合 `*_LAYOUT` 指向本次会话内的布局文件。同侧有多个候选时该侧不融合。当前会话共用一份输入配置和 Dashboard 绑定，左右命中不同型号族时两侧都不融合。内置配置的资源合并失败时，匹配侧仍保留设备身份并使用原版输入配置，额外手势可能不可用。

## 原手柄没有骨骼时

代理可以自行注册 `/input/skeleton/left` 或 `/input/skeleton/right`。生成会话配置时只给参与融合且缺少骨骼声明的一侧补上对应路径，保留现有骨骼元数据。还要检查目标应用是否将该路径绑定到骨骼动作。

裸手模式由 [手部转换器](../native/driver/hand_skeleton.h) 把 26 个 PICO 关节转换成 31 根 SteamVR 骨骼。实体模式优先重放当前设备提供的骨骼。没有原生骨骼的学习配置使用 `Estimated`，持握时回退至[固定握姿](../native/lighthouse-proxy/estimated_grip.h)，避免手型停在最后一帧裸手动作。该姿势不能反映真实手指运动。验证时应分别检查 `WithController` 和 `WithoutController`。

追踪等级在组件创建时确定。仅凭按键估算手型的设备应使用 `Estimated`。Index 使用 `Partial`。普通 PICO 裸手使用 `Full`。定义见 [Valve OpenVR 驱动文档](https://github.com/ValveSoftware/openvr/blob/master/docs/Driver_API_Documentation.md) 中的 `CreateSkeletonComponent`。

## 验证

在仓库根目录运行以下命令。离线构建依赖已缓存的工具链和 SDK。

```powershell
cargo test --locked --offline -p psvrp-core steamvr
./native/build-driver.ps1 -Offline
```

若本机配对了左右 Index，可在构建后对照内置配置。生成的报告位于本地 `target/controller-comparison`，包含设备序列号，请勿直接公开。仅资源对照时跳过未声明的骨骼等级。已直接使用预设的设备不会额外写入学习记录。两侧 JSON 均为 `verified` 后，才可用 `--compare` 对照对应的 `left-runtime.tsv` 和 `right-runtime.tsv`。

```powershell
cargo test --locked --offline -p psvrp-core export_comparison -- --ignored --nocapture
$out = "./target/controller-comparison"
./target/native/driver-build/Release/fusion_selection.exe --compare-assets "$out/left-assets.tsv" "$out/right-assets.tsv"
```

本机安装了 SteamVR 的 Vive 资源时，可运行 `cargo test --locked --offline -p psvrp-core installed_shared_models -- --ignored`。此测试配合模拟注册检查公共模型、左右角色、无原生骨骼时的回退和 Dashboard 文件生成。触摸板保持原义，不自动映射为游戏摇杆。

在 [布局测试](../native/tests/fusion_input.cpp) 覆盖组件、阈值、缺失能力和归零，在 [几何测试](../native/tests/fusion_selection.cpp) 覆盖左右握点，在 [集成测试](../native/tests/fusion_runtime.cpp) 核对实体关机时的身份、热接入、拖动、滚动、震动与骨骼。实机再检查两手交替拿放、单侧遮挡、应用动作来源和游戏内的手型。
