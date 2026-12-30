# Test only. The runtime, software Vulkan driver and models stay outside the release.
$ErrorActionPreference = 'Stop'
function Get-VerifiedArchive($url,$file,$sha) {
    curl.exe -fsSL --retry 3 $url -o $file
    if ($LASTEXITCODE -or (Get-FileHash $file).Hash -ne $sha) { throw "Invalid archive $file" }
}
Get-VerifiedArchive 'https://github.com/k4yt3x/video2x/releases/download/6.4.0/video2x-windows-amd64.zip' video.zip '0337b6dcae2bad2fd13e43fbdb73ef728d2f6289f37cc3617e87ac3a1a5cf793'
Get-VerifiedArchive 'https://github.com/pal1000/mesa-dist-win/releases/download/26.3.3/mesa3d-26.3.3-release-msvc.7z' mesa.7z '13e1eac06eae95235d9fc539479e76249aae620073db2a9f3724c25a4d92f48c'
Get-VerifiedArchive 'https://sdk.lunarg.com/sdk/download/1.4.370.0/windows/VulkanRT-X64-1.4.370.0-Components.zip' loader.zip 'c6da9e9a9cd77302e93fa4d1c5e1bbe7587abad80108d5dbebebe0d9ee9dd82f'
$root = "$env:APPDATA/VideoForge/video2x-6.4.0"
Expand-Archive video.zip $root
Expand-Archive loader.zip loader
Copy-Item 'loader/*/x64/vulkan-1.dll' $root
7z x mesa.7z -omesa 'x64/*' -y | Out-Null
if ($LASTEXITCODE) {throw 'Mesa extraction'}
$env:VK_DRIVER_FILES = (Resolve-Path 'mesa/x64/lvp_icd.x86_64.json').Path
$env:VK_ICD_FILENAMES = $env:VK_DRIVER_FILES
$env:PATH = "$PWD/mesa/x64;$env:PATH"
# Elevated Windows runners ignore Vulkan driver environment variables.
# Register only the test ICD on the disposable GitHub runner.
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Requires hosted Windows runner' }
$key = 'HKLM:\SOFTWARE\Khronos\Vulkan\Drivers'
if (!(Test-Path $key)) { New-Item -Path $key -Force | Out-Null }
New-ItemProperty -Path $key -Name $env:VK_DRIVER_FILES -PropertyType DWord -Value 0 | Out-Null
try {
$env:VK_LOADER_DEBUG = 'error,warn'
& "$root/video2x.exe" -l
if ($LASTEXITCODE) {throw 'Vulkan unavailable'}
New-Item -ItemType Directory -Force target/debug/deps | Out-Null
Copy-Item "$dir/*.dll","$dir/ffmpeg.exe","$dir/ffprobe.exe" target/debug/deps
$monitor=Start-Job -ScriptBlock {
    while ($true) {
        Start-Sleep 20
        Get-Process video2x,ffmpeg -ErrorAction SilentlyContinue | Select-Object ProcessName,CPU,WorkingSet64 | Format-Table | Out-String
    }
}
cargo +1.95.0 test --locked -- --ignored enhance_export compare_spatial_streams --nocapture --test-threads=1
$code=$LASTEXITCODE
Stop-Job $monitor
Receive-Job $monitor -ErrorAction SilentlyContinue
if ($code) { throw 'Video2X stream export failed' }
} finally {
    Remove-ItemProperty -Path $key -Name $env:VK_DRIVER_FILES
}
