@echo off
title ULTRON setup
cd /d "%~dp0"
echo.
echo  ===  ULTRON SETUP  ===
echo.
set "PY="
py -3.11 --version >nul 2>nul && set "PY=py -3.11"
if not defined PY py -3 --version >nul 2>nul && set "PY=py -3"
if not defined PY python --version >nul 2>nul && set "PY=python"
if not defined PY (echo Python is not installed. Install Python 3.11 from https://www.python.org/downloads/ and tick "Add python.exe to PATH". & pause & exit /b 1)
echo Using: %PY%
echo [1/4] Creating virtual environment...
if not exist .venv %PY% -m venv .venv || (echo Failed to create .venv & pause & exit /b 1)
call .venv\Scripts\activate.bat
python -m pip install --upgrade pip >nul
echo [2/4] Installing packages...
pip install -r requirements.txt || (echo Package install failed & pause & exit /b 1)
echo [3/4] Installing the AI engine (llama-cpp-python, CPU build)...
pip install llama-cpp-python --prefer-binary --only-binary=llama-cpp-python --extra-index-url https://abetlen.github.io/llama-cpp-python/whl/cpu || echo WARNING: AI engine not installed. See README, section Troubleshooting.
echo [4/4] Downloading the AI brain (about 2 GB)...
python scripts\download_models.py || echo WARNING: model download failed. Run setup.bat again later.
echo.
echo  Setup finished. Double-click run.bat to start Ultron.
echo  To start Ultron with Windows, double-click install_autostart.bat
echo.
pause
