@echo off
cd /d "%~dp0"
.venv\Scripts\python.exe app\main.py --full --debug
pause
