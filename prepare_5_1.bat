@echo off
setlocal
cd /d "%~dp0"
set "BUNDLE=vendor\ffmpeg-minimal"
if exist "%BUNDLE%\hardware-5.1.ok" goto ready
if exist "%BUNDLE%" (
 echo Existing FFmpeg preserved. Use a fresh project folder.
 exit /b 1
)
if not "%~1"=="" set "NWB_REFERENCE=%~f1"
if defined NWB_REFERENCE if exist "%NWB_REFERENCE%\ffmpeg.exe" set "NWB_REFERENCE=%NWB_REFERENCE%\ffmpeg.exe"
if not defined NWB_REFERENCE if exist "vendor\ffmpeg\bin\ffmpeg.exe" set "NWB_REFERENCE=%CD%\vendor\ffmpeg\bin\ffmpeg.exe"
if not defined NWB_REFERENCE (
 echo Drag the working FFmpeg folder from NWB 5.0.1 onto prepare_5_1.bat.
 pause
 exit /b 1
)
if not exist "%NWB_REFERENCE%" exit /b 1
if /i not "%NWB_REFERENCE:~-10%"=="ffmpeg.exe" exit /b 1
call build_ffmpeg_minimal.bat
if errorlevel 1 goto failed
:ready
if not exist "%BUNDLE%\hardware-5.1.ok" goto failed
if not exist "nwb-video.exe" (
 echo FFmpeg ready. Run build_minimal_windows.bat to compile Rust.
 exit /b 0
)
if exist "NWB-5.1" goto failed
if exist "NWB-5.1.new" goto failed
mkdir "NWB-5.1.new" || goto failed
xcopy "%BUNDLE%\bin" "NWB-5.1.new\" /I /E /Y /Q >nul || goto failed
xcopy "%BUNDLE%\licenses" "NWB-5.1.new\licenses\" /I /E /Y /Q >nul || goto failed
copy /y "nwb-video.exe" "NWB-5.1.new\" >nul || goto failed
copy /y "scripts\LICENSE-VMAF.txt" "NWB-5.1.new\" >nul || exit /b 1
copy /y "start_p_cores.bat" "NWB-5.1.new\" >nul || exit /b 1
copy /y "README_EN.md" "NWB-5.1.new\" >nul || goto failed
copy /y "README_RU.md" "NWB-5.1.new\" >nul || goto failed
ren "NWB-5.1.new" "NWB-5.1" || goto failed
echo Ready: "%CD%\NWB-5.1\nwb-video.exe"
pause
exit /b 0
:failed
echo Check the errors above. No existing release was replaced.
pause
exit /b 1
