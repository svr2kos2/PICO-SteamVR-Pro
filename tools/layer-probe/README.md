# PICO OpenXR layer probe

This separate local test APK renders a synthetic chart in Vulkan. It uses the headset client's Vulkan initialization, with no decoder, streaming, gaze, microphone or camera input. The test is independent of SteamVR. It is excluded from the client build.

## Run

Use Windows PowerShell 7.4+ and the Android SDK, NDK, JDK and OpenXR cache used by [the headset client](../../android/README.md). Run from the repository root. Select your device explicitly. Installation and startup place the test in the headset foreground.

```powershell
./tools/layer-probe/build.ps1
$device = 'your-device-id'
$app = 'dev.svr2k.layerprobe'
adb -s $device install -r target/layer-probe/layer-probe.apk
adb -s $device shell am force-stop $app
adb -s $device shell am start -W -n "$app/.MainActivity" --ei mode 9
```

A fixed test exits after 90 seconds. Stop the probe before starting another mode. Running without a mode cycles through all modes, eight seconds each. Remove the APK with `adb -s $device uninstall $app`.

| Mode | Full view, per eye | Chart |
|---|---|---|
| 0 / 2 / 4 | 960×888 / 2592×2400 / 3840×3552 | Drawn directly into the full view |
| 1 / 3 / 5 | Same three resolutions | Second stereo Projection |
| 6 / 7 | 960×888 / 3840×3552 | One Quad per eye, eye-specific visibility, distance 10 m |
| 8 | No wide layer | Narrow Projection alone |
| 9 / 10 | 2592×2400 | Wide image on one side and independent Projection on the other, sides reversed in 10 |
| 11 | 960×888 | Split control with a deliberately undersampled wide image |
| 12 | 2592×2400 | Motion direction control with a narrow projection on the right |
| 13 | 3840×3552 | Higher-frequency motion control with a narrow projection on the right |

Each detail layer covers 30° × 30° with 1536×1536 samples per eye. The test uses the same LOCAL-space view poses for both layers at predicted display time. The center is fixed in view. The shader generates new content every frame, including a moving marker. A mode has one more tick above the chart than its mode number.

## Through the lens

Use mode 11 to check that the difference is visible. Then use modes 9 and 10. The cyan underline marks the side drawn by the independent layer. Compare corresponding bands across the center line, keeping the eye centered. Repeat with the sides exchanged. Both eyes see the same assignment.

The seven rows from top to bottom are 3, 6, 9, 12, 14, 17 and 20 cycles per tangent-plane unit. One unit is approximately 1° near the axis. At the measured horizontal half angle of 0.829007 rad the full-view sampling density is `width * pi / (360 * tan(0.829007))`. The 2592-wide image has 20.73 samples per unit at the center. Its 17 and 20 rows fold to about 3.73 and 0.73 cycles per unit, so the bottom row shows roughly five broad cycles per half. The underlying narrow layer has 50.02 samples per unit and can represent both frequencies.

Look for **correct fine stripes** on the underlined side where broad false stripes appear on the other. A uniform blur or different brightness is inconclusive. A focused, sufficiently sampled through-lens photo can confirm fine detail. Capture the four colored markers, avoid auto sharpening, compare both assignments, and rule out camera aliasing. Comparing different positions on one lens without reversing sides can confound the test.

Modes 12 and 13 each use three moving rows. The top row is a direction reference. All three rows advance one cycle every 30 rendered frames. The probe reverses the input direction between tests.

| Mode | Input direction | Cycles per unit, top to bottom | Wide samples per unit | Signed frequencies of lower rows on wide side |
|---|---|---|---|---|
| 12 | Right | 5 / 12 / 14 | 20.73 | −8.73 / −6.73 |
| 13 | Left | 5 / 16.5 / 18 | 30.71 | −14.21 / −12.71 |

Negative spatial frequency reverses the apparent drift if the aliases dominate. Correct drift of the fine grating on the right with reversed drift on the left is evidence against ordinary resampling to that grid. Filtering may suppress motion, so ask the observer to report each row before discussing expected direction. A single PNG cannot test motion.

## Runtime and mirror diagnostics

```powershell
adb -s $device shell dumpsys xrtruntime info_only
adb -s $device shell atrace -a com.pico.xr.openxr_runtime -b 8192 -t 1 gfx |
    Select-String 'RenderMeta|Layer Merge Shader|BindFBO|num_layers:|Projection layer|Quad layer'
adb -s $device logcat -d -t 4000 -s LayerProbe:I PxrMetric:I
```

Check for extra system layers in both main compositor slots. A temporary guardian notification adds a Projection even to a single-layer app. Repeat the trace after it disappears. `Layer Merge Shader Status` is a shader status event. Neither that marker nor the size of the display output gives an intermediate texture size.

While the opaque test is focused and the display is on, take a spatial PNG with a fresh filename.

```powershell
pico-cli capture screenshot --device $device --spatial --size 3840x3552 --out target/layer-probe/test.png
$m = ./tools/layer-probe/analysis.ps1 target/layer-probe/test.png
$m | Select-Object Valid, Reason, ModeId, ScaleX, Nyquist
$m.Bands | Format-Table Frequency, Resolvable, Contrast, R2, PeakFrequency, PeakContrast
# Split tests also have $m.Left and $m.Right.
```

Use the matching mode and check all four markers. The analyzer estimates a homography from the markers, then fits sines and cosines at original pixel positions. Contrast is relative amplitude in PNG code values. R² indicates how much variance that frequency explains. PeakFrequency is a separate Hann-windowed search over a central strip, sampled at 1/32 cycle per unit. It exposes strong aliases even when the expected-frequency fit is weak. The reported Nyquist limit applies only to the saved image. The search includes aliases even in rows whose true frequency cannot be resolved. Do not interpret mirror contrast as optical MTF or compare absolute contrast between layers with different color transfer.

## B3110 observations (PICO OS 6.4.0, XRRuntime 2.2.0)

* In the spatial mirror, the 960-wide baked control turned 6 and 9 into peaks near 1.69 and 1.31. The narrow Projection preserved 6 and 9 above all three base sizes, as did the narrow layer alone. The Quads preserved both within 0.04 cycles per unit.
* The narrow Projection produced peaks near 8.72, 6.72, 3.72 and 0.72 for the bottom four rows at all three base sizes. The same aliases appeared with the narrow layer alone and when requesting 2592×2400, 3840×3552 and 5120×4736 output for mode 1. These match the 20.73-sample grid. The presentation thread reported a 2592×2400 target and separate layer rendering.
* The display compositor reported 4160×2176 and global scaling off. The display mode and output target use the same dimensions. These values alone cannot be interpreted as a uniform per-eye grid. The Android physical display capture failed. This experiment does not determine whether there is a low-resolution pre-pass in the optical path.
* After the guardian layer disappeared, modes 0, 2, 4 and 8 had one layer and no merge marker. Modes 1, 3, 5, 6, 7, 9, 10 and 11 had two or three layers and a merge marker for each eye during warp submission.
* In modes 9 and 10 the spatial PNG showed the same broad aliases on both sides. In the headset, the observer saw broad bands on the full-view side, finer stripes on the independent projection and a gray field at the finest frequency on that side. The difference followed the layer when sides were swapped.
* In mode 12 the observer reported leftward motion on the left and rightward motion on the right. This agrees with the wide grid's expected alias and the independent layer's original motion.
* In mode 13 the observer could barely resolve lines and inferred rightward motion on the left and leftward motion on the right from edges, with low confidence. They also reported slight moiré on the left and none on the right. This is suggestive only. There was no confident row-by-row identification at 16.5 or 18 cycles per unit.

The headset results argue against a simple uniform 2592-wide full-view resampling step that constrains both layers equally. They leave open internal filtering, a higher-resolution intermediate, nonuniform sampling and separate regional passes. The 3840-wide comparison does not establish a higher optical resolution limit. This was a single-observer test of synthetic input with a fixed center. A streamed inset also needs sufficiently detailed source pixels, accurate registration and acceptable latency.
