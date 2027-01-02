# SteamVR 加载场景透视

VRChat 的六面天空盒会写入不透明的系统层。开启「排除浮窗」时，驱动会把整片背景当作浮窗保护。这里的两个 D3D11 shader 配合驱动的 `DirectComposite`，让天空盒和装饰网格跟随已有的透视强度，同时保留加载卡片。

- `marker.hlsl` 检查六面天空盒的变换和材质参数，在不透明像素的 sRGB 各通道最低位写入坐标标记。
- `grid-mask.hlsl` 在每个 2×2 块中留出一个采样点，并补偿其余网格像素的权重。关闭透视后仍能看到网格，线条采样会略有变化。此补丁不修改安全边界。
- 驱动只在单层系统画面的覆盖率计算中检查相邻 3×3 个块。加载卡片等后绘制的内容会覆盖标记，继续按原始 Alpha 处理。诊断构建可定义 `PSVRP_ALPHA_PROBE`，每秒记录双眼覆盖率统计，默认关闭。

## 生成与安装

需要包含上述识别逻辑的 PC 驱动、Python 3.9+ 和 Windows SDK 10.0.26100.0 的 x64 FXC。脚本只接受实测版本的合成器、原始 shader 和编译结果，生成前后均校验 SHA-256。脚本只写新目录，常规驱动安装不会替换 SteamVR 文件。

退出 SteamVR，按实际安装路径调整 `$vr`，在仓库根目录运行以下 PowerShell 命令。替换文件会影响共享该 SteamVR 安装的应用。请保留输出旁的原件备份。

```powershell
$ErrorActionPreference = 'Stop'
$vr = 'C:\Program Files (x86)\Steam\steamapps\common\SteamVR'
$fxc = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe'
$shaders = Join-Path $vr 'resources\shaders\d3d11'
$work = Join-Path $env:LOCALAPPDATA 'PSVRP-Pro\steamvr-sky-grid'
$out = Join-Path $work 'patched'
$backup = Join-Path $work 'original'
python tools/steamvr-passthrough/build.py $vr $out --fxc $fxc
if ($LASTEXITCODE) { throw 'Shader generation failed' }
New-Item -ItemType Directory -Path $backup
$names = 'distort_geom_ps.fxo', 'distort_geom_grid_ps.fxo'
foreach ($name in $names) { Copy-Item (Join-Path $shaders $name) $backup }
foreach ($name in $names) { Copy-Item (Join-Path $out $name) $shaders -Force }
```

重启 SteamVR 后，在 VRChat 加载页切换透视，检查背景和网格是否一起变化、卡片是否保持清晰。

## 恢复

同一版本下退出 SteamVR，沿用上面的路径变量执行以下命令。若 SteamVR 已升级，请用 Steam 的文件完整性验证恢复对应版本，避免覆盖新版文件。

```powershell
foreach ($name in $names) { Copy-Item (Join-Path $backup $name) $shaders -Force }
```
