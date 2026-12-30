@echo off
setlocal EnableExtensions DisableDelayedExpansion
rem For a checkout, only use the explicit Rune preview output. The standalone
rem archive has the same launcher next to its two binaries.
set "RUNE_DIR=%~dp0target\rune-preview\debug"
if not exist "%~dp0Cargo.toml" set "RUNE_DIR=%~dp0."
if not exist "%RUNE_DIR%\xenterm.exe" goto missing
if not exist "%RUNE_DIR%\xenterm-rdp.exe" goto missing
set "XENTERM_DATA_DIR="
set "MEATSHELL_DATA_DIR="
if /i "%~1"=="--version" goto version
if not "%~1"=="" goto usage
if not defined LOCALAPPDATA goto usage
rem A clean profile by default. Never borrow the desktop product profile.
"%RUNE_DIR%\xenterm.exe" --data-dir "%LOCALAPPDATA%\XenTerm\RunePreview"
exit /b %errorlevel%
:version
"%RUNE_DIR%\xenterm.exe" --version
exit /b %errorlevel%
:missing
echo The Rune preview is incomplete. Build it with scripts\build-rune-preview.ps1 or extract the entire preview archive. 1>&2
exit /b 1
:usage
echo Usage: Start-Rune-Preview.cmd [--version] 1>&2
echo Local AppData must be available. To choose a profile, use xenterm.exe --data-dir DIR. 1>&2
exit /b 2
