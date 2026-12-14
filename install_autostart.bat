@echo off
rem Starts Ultron automatically when you log in to Windows.
cd /d "%~dp0"
set "TARGET=%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\Ultron.vbs"
> "%TARGET%" echo Set sh = CreateObject("WScript.Shell")
>> "%TARGET%" echo sh.CurrentDirectory = "%~dp0"
>> "%TARGET%" echo sh.Run """%~dp0.venv\Scripts\pythonw.exe"" ""%~dp0app\main.py""", 0, False
echo Ultron will now start with Windows.
echo (To undo: run uninstall_autostart.bat)
pause
