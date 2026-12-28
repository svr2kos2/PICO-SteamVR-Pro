#Requires -Version 7.4
# Build a standalone local test APK using the same SDK cache as the Android client.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$src = $PSScriptRoot
$android = (Resolve-Path "$src\..\..\android").Path
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }
$jdk = if ($env:JAVA_HOME) { $env:JAVA_HOME } else { 'C:\Program Files\Android\Android Studio\jbr' }
$bt = "$sdk\build-tools\36.0.0"
$api = "$sdk\platforms\android-35\android.jar"
$ndk = "$sdk\ndk\28.2.13676358"
$cc = "$ndk\toolchains\llvm\prebuilt\windows-x86_64\bin\clang++.exe"
$glslc = "$ndk\shader-tools\windows-x86_64\glslc.exe"
$loader = 'OpenXR_Native_SDK/OpenXR/pico/loader/lib/arm64-v8a/libopenxr_loader.so'
$out = New-Item -ItemType Directory -Force -Path "$src\..\..\target\layer-probe"
$oldJava = $env:JAVA_HOME
Push-Location $out.FullName
try {
    $env:JAVA_HOME = $jdk
    New-Item -ItemType Directory -Force -Path 'classes','stage/lib/arm64-v8a' | Out-Null
    tar.exe -xf "$android\.xr-sdk\openxr_loader_for_android-1.1.53.aar" 'prefab/modules/headers/include'
    tar.exe -xf "$android\.xr-sdk\pico-3.0.0.zip" $loader
    Copy-Item -LiteralPath $loader -Destination 'stage/lib/arm64-v8a' -Force
    foreach ($shader in 'stream.vert','stream.frag','chart.vert','chart.frag') {
        $dir = if ($shader.StartsWith('chart')) { $src } else { "$android\shaders" }
        & $glslc --target-env=vulkan1.1 -O -mfmt=c "$dir\$shader" -o "$shader.h"
    }
    & $glslc --target-env=vulkan1.1 -O -mfmt=c -DPSVRP_PERIPHERAL_VRS "$android\shaders\stream.vert" -o stream.vrs.vert.h
    $options = @('--target=aarch64-linux-android31','-std=c++20','-fPIC','-shared','-static-libstdc++',
        '-O2','-Wall','-Wextra','-Werror','-Wno-missing-field-initializers','-Wl,-z,max-page-size=16384',
        '-Wl,--no-undefined','-Iprefab/modules/headers/include',"-I$android\cpp",'-I.')
    & $cc @options "$src\probe.cpp" "$android\cpp\renderer.cpp" -Lstage/lib/arm64-v8a -lopenxr_loader -llog -lvulkan -lmediandk -landroid -o stage/lib/arm64-v8a/liblayerprobe.so
    & "$jdk\bin\javac.exe" -encoding UTF-8 --release 11 -cp $api -d classes "$src\MainActivity.java"
    & "$jdk\bin\jar.exe" cf classes.jar -C classes .
    & "$bt\d8.bat" --min-api 31 --lib $api --output stage classes.jar
    if (!(Test-Path local-test.keystore)) {
        & "$jdk\bin\keytool.exe" -genkeypair -keystore local-test.keystore -storepass android -keypass android -alias probe -keyalg RSA -validity 365 -dname 'CN=Local Layer Probe'
    }
    & "$bt\aapt2.exe" link -I $api --manifest "$src\AndroidManifest.xml" -o base.apk
    & "$jdk\bin\jar.exe" uf base.apk -C stage classes.dex -C stage lib
    & "$bt\zipalign.exe" -f -p 4 base.apk aligned.apk
    & "$bt\apksigner.bat" sign --ks local-test.keystore --ks-pass pass:android --out layer-probe.apk aligned.apk
    & "$bt\aapt2.exe" dump permissions layer-probe.apk
    Get-Item layer-probe.apk
} finally {
    $env:JAVA_HOME = $oldJava
    Pop-Location
}
