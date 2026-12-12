@echo off
rem Builds euphoria in release mode: build\release\euphoria.exe
rem Usage: build.bat          release build
rem        build.bat test     run the test suite
rem        build.bat run      build, then start the app
setlocal
cd /d "%~dp0"

where cargo >nul 2>nul
if errorlevel 1 (
    echo cargo was not found. Install Rust from https://rustup.rs and try again.
    goto :fail
)

if /i "%~1"=="test" (
    cargo test --target-dir build
    if errorlevel 1 goto :fail
    echo.
    echo All tests passed.
    goto :done
)

cargo build --release --target-dir build
if errorlevel 1 goto :fail

echo.
echo Built: %~dp0build\release\euphoria.exe

if /i "%~1"=="run" start "" "%~dp0build\release\euphoria.exe"
goto :done

:fail
echo.
echo Build failed.
call :pause_if_double_clicked
exit /b 1

:done
call :pause_if_double_clicked
exit /b 0

rem Keep the window open when the script was started from Explorer.
:pause_if_double_clicked
echo %cmdcmdline% | find /i "/c" >nul && pause
exit /b 0
