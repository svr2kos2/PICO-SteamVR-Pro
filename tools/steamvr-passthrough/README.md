# SteamVR 透视 Shader

PC 核心在启动 `vrserver` 前临时替换 12 个 D3D11 Shader，覆盖默认空间、星空、Dashboard 场景背景、加载天空盒和装饰网格。普通和私有 SteamVR 模式共享这个步骤，沿用原来的配置、绑定和 OpenHouse 选择。用户无需安装 Python 或 FXC。

- 补丁只适用于已验证的 SteamVR 2.19.7 构建。应用前校验合成器和全部文件的 SHA-256。版本不匹配或没有写权限时跳过增强，仍可启动 SteamVR。写入失败时回滚本轮已替换的文件。
- 透视开关只改变画面合成。补丁跟随 SteamVR 会话，头显暂时断开或关闭透视时仍然保留。会话结束后逐个核对补丁并还原原件。外部更新过的文件保持原样。
- 核心被强制关闭时，补丁可能暂时留在共享的 SteamVR 目录中。下次启动核心且 SteamVR 空闲时，会从内嵌差异还原已知补丁，包括旧版手动安装的同一组文件。若 SteamVR 已升级且文件不完整，可通过 Steam 的文件完整性验证修复。

## VRChat 加载场景

VRChat 的六面天空盒会写入不透明的系统层。开启「排除浮窗」时，驱动会把整片背景当作浮窗保护。这里的两个 D3D11 shader 配合驱动的 `DirectComposite`，让天空盒和装饰网格跟随已有的透视强度，同时保留加载卡片。

- `marker.hlsl` 检查六面天空盒的变换和材质参数，在不透明像素的 sRGB 各通道最低位写入坐标标记。
- `grid-mask.hlsl` 在每个 2×2 块中留出一个采样点，并补偿其余网格像素的权重。关闭透视后仍能看到网格，线条采样会略有变化。此补丁不修改安全边界。
- 驱动只在单层系统画面的覆盖率计算中检查相邻 3×3 个块。加载卡片等后绘制的内容会覆盖标记，继续按原始 Alpha 处理。诊断构建可定义 `PSVRP_ALPHA_PROBE`，每秒记录双眼覆盖率统计，默认关闭。

## 开发和验证

在仓库根目录使用 Python 3.9+ 和 Windows SDK 10.0.26100.0 的 x64 FXC 复现天空盒和网格两个 Shader。输入使用原版 SteamVR，输出使用新目录。以下命令只生成文件。

```powershell
$vr = 'C:\Program Files (x86)\Steam\steamapps\common\SteamVR'
$fxc = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe'
python tools/steamvr-passthrough/build.py $vr .local/sky-grid --fxc $fxc
```

更新差异时，在本地准备 `stock`（12 个原件）、`patched`（12 个经验证的补丁文件）和同版本的 `vrcompositor.exe`，均放在测试目录下。差异清单中的每一项依次表示跳过的字节数、原始字节和替换字节，二进制字段使用 Base64。提交前核对原件及补丁的 SHA-256，避免把未验证的文件加入白名单。

```powershell
$env:PSVRP_SHADER_FIXTURE = "$PWD\.local\steamvr-session-shaders"
python tools/steamvr-passthrough/deltas.py "$env:PSVRP_SHADER_FIXTURE\stock" "$env:PSVRP_SHADER_FIXTURE\patched" pc/core/src/steamvr/shaders/steamvr-2.19.7.json
cargo test --locked -p psvrp-core steamvr::shaders -- --include-ignored
```

测试使用临时副本，要求 SteamVR 已退出。实机验证时，在加载页切换透视，检查背景和网格是否一起变化、卡片是否保持清晰。退出后对照原件哈希。
