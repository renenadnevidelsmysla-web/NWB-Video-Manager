@echo off
setlocal
cd /d "%~dp0"
if not defined MSYS2_ROOT set "MSYS2_ROOT=C:\msys64"
if not exist "%MSYS2_ROOT%\usr\bin\bash.exe" (
  echo ERROR: Install MSYS2 from https://www.msys2.org/ and update it first.
  echo Optional: set MSYS2_ROOT to the installation directory.
  exit /b 1
)
if not defined NWB_BUILD_JOBS set "NWB_BUILD_JOBS=%NUMBER_OF_PROCESSORS%"
set "MSYSTEM=UCRT64"
set "CHERE_INVOKING=1"
"%MSYS2_ROOT%\usr\bin\bash.exe" -lc "exec bash scripts/build_ffmpeg_minimal.sh --install-deps"
if errorlevel 1 exit /b %errorlevel%
echo Minimal FFmpeg candidate built and checked.
