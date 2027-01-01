# 手柄融合适配指南

Lighthouse 融合代理位于上游驱动和 SteamVR 之间，让物理手柄与裸手共用同一设备身份，按侧独立切换激光、握持和输入释放。用户操作说明见[手柄自动融合](streaming.md#手柄自动融合)。

## 本机预设与自动学习

[核心](../pc/core/src/steamvr.rs)启动时读取 `%LOCALAPPDATA%\openvr\openvrpaths.vrpath`，扫描运行时 `drivers/*/resources/input/*.json`，列出可识别主点击与指针的 Lighthouse 控制器（过滤 Tracker 与冲突声明）。仅在个人 SteamVR 环境、启用手追且打开融合时生效，不改动 SteamVR 安装文件。

1. **资源匹配**（[learn_assets.rs](../pc/core/src/steamvr/learn_assets.rs)）：读个人配置 `lighthouse/*/config.json`，匹配输入配置、模型握点/射线变换和 Dashboard 绑定。左右共用型号且配对文件未标侧别时，等上游驱动报告角色。
2. **预设直用 / 观察学习**（[observation.h](../native/lighthouse-proxy/observation.h)）：信息齐全时直接启用预设（Index 1.0 骨骼等级为 `Partial`，其余默认 `Estimated`）。缺失时先观察上游注册的属性和组件声明，在退出和下次启动时由 [learning.rs](../pc/core/src/steamvr/learning.rs) 核对后启用 `learned` 布局。
3. **约束**：每侧须唯一匹配，左右共享同一份输入配置和 Dashboard 绑定（暂不支持同会话混用两个型号族）；声明摇杆须同时匹配两根轴。自动识别在资源不完整时回退旧版 Index 适配，指定型号不会回退到其他型号。

学习缓存位于 `%LOCALAPPDATA%\PSVRP-Pro\steamvr\controller-learning-v1\`（每个序列号一份原始 TSV 与供查看的核对 JSON）。需要重新学习时，关闭 SteamVR 后删除对应文件即可。

## 模块分工

| 职责 | 入口 | Index 参考实现 |
| --- | --- | --- |
| 识别设备、定位输入配置与模型 | [controllers.rs](../pc/core/src/steamvr/controllers.rs) | [controllers/index.rs](../pc/core/src/steamvr/controllers/index.rs) |
| 注册 SteamVR 设备、输入与几何参数 | [registry.h](../native/include/controllers/registry.h) | [controllers/index.h](../native/include/controllers/index.h) |
| 拿放选择、激光归属、输入代理 | [fusion_selection.h](../native/lighthouse-proxy/fusion_selection.h)、[laser_focus.h](../native/include/laser_focus.h)、[fusion_input.h](../native/lighthouse-proxy/fusion_input.h) | 共用 |

## 新增内置型号配置

1. 对照 `lighthouse/<设备目录>/config.json` 核对厂商、型号、渲染模型、角色和序列号格式，参考 `controllers/index.rs` 加入 Rust `SUPPORTED`。
2. 在驱动侧新增 [Profile](../native/include/controllers/profile.h) 并加入 C++ `supported`。两端 ID（1–31 位小写字母/数字/`_`/`-`）、序列号规则、控制器类型和模型名须完全一致。
3. 列出原驱动实际注册的路径与类型：主点击标 `Role::Trigger`（单独设按下/释放阈值），成对双向轴标 `StickX` / `StickY`（无摇杆省略），无震动设 `haptic = nullptr`。未声明的原生组件可能透传而无法在交接时归零。
4. 从 `/pose/raw` 局部系测量左右握点和射线尖端（位移米、旋转按 X/Y/Z 角度），切勿把原点当握点。
5. 核对 [fusion_profile.rs](../pc/core/src/steamvr/fusion_profile.rs) 能正常解析输入配置、Dashboard 绑定和模型组件，更新面板列表与说明。

核心通过环境变量 `PSVRP_FUSION_LEFT`、`PSVRP_FUSION_RIGHT` 传序列号，`*_PROFILE` 传内置 ID 或保留值 `learned`（后者配合 `*_LAYOUT` 指向本次会话布局文件）。

## 无原生骨骼手柄

代理会为缺失骨骼声明的融合侧补建 `/input/skeleton/left` 或 `right`：

- **裸手模式**：[hand_skeleton.h](../native/driver/hand_skeleton.h) 把 26 个 PICO 关节转为 31 根 SteamVR 骨骼。
- **实体模式**：无原生骨骼的学习配置使用 `Estimated` 等级与[固定握姿](../native/lighthouse-proxy/estimated_grip.h)（不反映真实手指动作）。Index 为 `Partial`，普通 PICO 裸手为 `Full`。

## 验证

```powershell
cargo test --locked --offline -p psvrp-core steamvr
.\native\build-driver.ps1 -Offline
```

- 已配对左右 Index 时对照内置配置（报告输出到 `target/controller-comparison`）：

```powershell
cargo test --locked --offline -p psvrp-core export_comparison -- --ignored --nocapture
.\target\native\driver-build\Release\fusion_selection.exe --compare-assets .\target\controller-comparison\left-assets.tsv .\target\controller-comparison\right-assets.tsv
```

- 已装 Vive 资源时检查公共模型与回退：`cargo test --locked --offline -p psvrp-core installed_shared_models -- --ignored`
- C++ 单元与集成测试：[fusion_input.cpp](../native/tests/fusion_input.cpp)、[fusion_selection.cpp](../native/tests/fusion_selection.cpp)、[fusion_runtime.cpp](../native/tests/fusion_runtime.cpp)。
