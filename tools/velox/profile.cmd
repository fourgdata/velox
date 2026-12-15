@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Profile-Velox.ps1" %*
pause
