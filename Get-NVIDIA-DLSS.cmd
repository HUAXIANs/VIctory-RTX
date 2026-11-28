@echo off
rem Downloads NVIDIA Streamline (DLSS 4 Super Resolution, Frame Generation, Reflex; ~70 MB)
rem directly from NVIDIA's official GitHub into nvidia-sdk\Streamline\bin\x64.
rem Those binaries are NVIDIA's under NVIDIA's licences and are NOT shipped in this repository.
setlocal
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\get-nvidia-sdks.ps1" %*
echo.
pause
