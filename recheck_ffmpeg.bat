@echo off
setlocal
cd /d "%~dp0"
if not defined MSYS2_ROOT set "MSYS2_ROOT=C:\msys64"
set "NWB_CANDIDATE=%~1"
if not "%~2"=="" set "NWB_REFERENCE=%~f2"
set "MSYSTEM=UCRT64"
set "CHERE_INVOKING=1"
"%MSYS2_ROOT%\usr\bin\bash.exe" -lc "exec bash scripts/recheck_ffmpeg.sh"
exit /b %errorlevel%
