@echo off
setlocal
cd /d "%~dp0"
powershell -NoProfile -Command "$ErrorActionPreference='Stop'; $p='NWB_source_'+(Get-Date -Format yyyyMMdd_HHmmss)+'.zip'; Compress-Archive -LiteralPath @('build.rs','src','assets','tests','scripts','Cargo.toml','Cargo.lock','README_RU.md','prepare_5_1.bat','build_ffmpeg_minimal.bat','build_minimal_windows.bat','recheck_ffmpeg.bat','start_p_cores.bat','pack_sources.bat','.gitignore') -DestinationPath $p; Write-Host $p"
if errorlevel 1 exit /b 1
