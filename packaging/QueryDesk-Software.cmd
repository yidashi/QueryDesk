@echo off
setlocal
echo Starting QueryDesk with software rendering (WARP)...
echo Startup log: "%LOCALAPPDATA%\QueryDesk\startup.log"
start "" /wait "%~dp0QueryDesk.exe" --software
set "result=%errorlevel%"
if "%result%"=="0" exit /b 0
echo QueryDesk failed to start or exited unexpectedly. Exit code: %result%
pause
exit /b %result%
