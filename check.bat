@echo off
title ULTRON health check
cd /d "%~dp0"
chcp 65001 >nul
if exist .venv\Scripts\python.exe (
  .venv\Scripts\python.exe scripts\check.py %*
) else (
  echo The .venv folder is missing: double-click setup.bat first.
)
pause
