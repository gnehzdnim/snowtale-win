@echo off
setlocal
rem ---------------------------------------------------------------------------
rem SnowTale for Windows - one-click build
rem   Requires: rustup (GNU toolchain) + WinLibs mingw64 (installed 2026-12-11)
rem ---------------------------------------------------------------------------
set "PATH=%LOCALAPPDATA%\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin;%USERPROFILE%\.cargo\bin;%PATH%"

cd /d "%~dp0"

echo Building SnowTale (release)...
cargo build --release --bin snowtale-win
if errorlevel 1 goto :failed

echo.
echo Build OK:
echo   %~dp0target\release\snowtale-win.exe
echo.
echo Double-click that exe to run. Ctrl+Alt+Q quits.
pause
exit /b 0

:failed
echo.
echo Build FAILED - see the messages above.
pause
exit /b 1
