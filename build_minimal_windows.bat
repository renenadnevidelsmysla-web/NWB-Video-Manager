@echo off
setlocal
cd /d "%~dp0"
set "BUNDLE=vendor\ffmpeg-minimal"
set "STAGE=dist-minimal.new"
if not exist "%BUNDLE%\hardware-5.1.ok" (
  echo ERROR: Run build_ffmpeg_minimal.bat first and resolve all reported checks.
  exit /b 1
)
if not exist "%BUNDLE%\bin\ffmpeg.exe" exit /b 1
if not exist "%BUNDLE%\bin\ffprobe.exe" exit /b 1
if not exist "%BUNDLE%\bin\*.dll" exit /b 1
if exist "dist-minimal" (
  echo Existing dist-minimal kept. Rename it before creating another release.
  exit /b 1
)
if exist "%STAGE%" (
  echo Existing %STAGE% kept. Rename or remove that incomplete stage manually.
  exit /b 1
)
where cargo >nul 2>nul
if errorlevel 1 exit /b 1
set "NWB_TEMP_ID="
set "CARGO_TARGET_DIR=%CD%\target"
if /I "%~1"=="compact" (
  for /f %%G in ('powershell -NoProfile -Command "[guid]::NewGuid().ToString()"') do set "NWB_TEMP_ID=%%G"
)
if /I "%~1"=="compact" if not defined NWB_TEMP_ID exit /b 1
if /I "%~1"=="compact" set "CARGO_TARGET_DIR=%CD%\.build-%NWB_TEMP_ID%"
if /I "%~1"=="compact" (
 mkdir "%CARGO_TARGET_DIR%" || exit /b 1
)
cargo build --locked --release --target x86_64-pc-windows-msvc
if errorlevel 1 exit /b %errorlevel%
mkdir "%STAGE%" || exit /b 1
copy /y "%CARGO_TARGET_DIR%\x86_64-pc-windows-msvc\release\nwb-video.exe" "%STAGE%\" >nul || exit /b 1
copy /y "%BUNDLE%\bin\ffmpeg.exe" "%STAGE%\" >nul || exit /b 1
copy /y "%BUNDLE%\bin\ffprobe.exe" "%STAGE%\" >nul || exit /b 1
copy /y "%BUNDLE%\bin\*.dll" "%STAGE%\" >nul || exit /b 1
copy /y "%BUNDLE%\bin\fonts.conf" "%STAGE%\" >nul || exit /b 1
xcopy "%BUNDLE%\licenses" "%STAGE%\licenses\" /E /I /Y /Q >nul || exit /b 1
copy /y "scripts\LICENSE-VMAF.txt" "%STAGE%\LICENSE-VMAF.txt" >nul
for %%F in (README_EN.md README_RU.md start_p_cores.bat) do (
  copy /y "%%F" "%STAGE%\" >nul || exit /b 1
)
ren "%STAGE%" "dist-minimal" || exit /b 1
if /I "%~1"=="compact" cargo clean --target-dir "%CARGO_TARGET_DIR%"
powershell -NoProfile -Command "$n=(Get-ChildItem -LiteralPath dist-minimal -File -Recurse | Measure-Object Length -Sum).Sum; Write-Host ('dist-minimal {0:N2} MiB' -f ($n/1MB))"
echo Release: %CD%\dist-minimal
