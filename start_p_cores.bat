@echo off
setlocal
cd /d "%~dp0"
set NWB_P_CORES_ONLY=1
if exist "nwb-video.exe" (start "" "nwb-video.exe") else (start "" "dist\nwb-video.exe")
