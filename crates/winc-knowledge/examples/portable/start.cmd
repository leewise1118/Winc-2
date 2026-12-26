@echo off
setlocal
set "WINC_AGENT_HISTORY_PEER="
if not defined PDE_ROOT for %%I in ("%~dp0..\..\..\..\..") do if exist "%%~fI\Apps\Winc\package.json" set "PDE_ROOT=%%~fI"
if not defined PDE_ROOT goto standalone
if not exist "%PDE_ROOT%\Apps\Winc\package.json" goto standalone
if not exist "%PDE_ROOT%\Apps\Python\runtime\windows-x64\python.exe" goto standalone
"%PDE_ROOT%\Apps\Python\runtime\windows-x64\python.exe" -I -B "%~dp0start.py" %*
if not errorlevel 1 exit /b 0
echo Could not prepare the Winc demo. Check the message above.
if /i not "%~1"=="--configure-only" pause
exit /b 1

:standalone
if /i "%~1"=="--configure-only" (
    echo PDE unavailable. Local settings retained.
    exit /b 0
)
if "%~1"=="" (
    start "" "%~dp0winc.exe" --new-instance "%~dp0start.md"
) else (
    start "" "%~dp0winc.exe" --new-instance %*
)
exit /b %errorlevel%
