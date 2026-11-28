@echo off
rem VIctory-RTX one-click Windows launcher (scripts\play-nvidia.ps1).
rem First time: drag your own dump folder (containing game_scarlett_master.exe) onto this file,
rem or double-click to enter the folder path. Saved to game-folder.txt (git-ignored) for future runs.
setlocal
cd /d "%~dp0"
if "%~1"=="" (
  powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\play-nvidia.ps1"
) else (
  powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\play-nvidia.ps1" -Game "%~1" %2 %3 %4 %5 %6 %7 %8 %9
)
if errorlevel 1 pause
