@echo off
setlocal EnableExtensions
cd /d "%~dp0\..\.."
if errorlevel 1 exit /b 1

rem Always build from this checkout. Retain a custom target directory when set.
if not exist "Cargo.toml" (
  echo ERROR: Cargo.toml was not found in %CD%
  exit /b 1
)
set "CARGO_BUILD_JOBS=8"
if not defined ANICRAFT_PYTHON_HOME set "ANICRAFT_PYTHON_HOME=C:\Python\3.14.6"
set "PYO3_PYTHON=%ANICRAFT_PYTHON_HOME%\python.exe"
if not exist "%PYO3_PYTHON%" (
  echo ERROR: Python 3.14 not found: "%PYO3_PYTHON%"
  exit /b 1
)
if not exist "%ANICRAFT_PYTHON_HOME%\python314.dll" (
  echo ERROR: python314.dll not found in "%ANICRAFT_PYTHON_HOME%"
  exit /b 1
)

rem The displayed build timestamp requires this source file in the current checkout.
findstr /C:"ANICRAFT_BUILD_TIMESTAMP" "src\start.rs" >nul
if errorlevel 1 (
  echo ERROR: src\start.rs does not include the build timestamp code.
  echo Install the earlier start.rs update before building.
  exit /b 1
)

rem Explicitly bind the Cargo output to the same path packaged below.
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%CD%\target"
set "RELEASE_DIR=%CARGO_TARGET_DIR%\release"
if defined CARGO_BUILD_TARGET set "RELEASE_DIR=%CARGO_TARGET_DIR%\%CARGO_BUILD_TARGET%\release"

rem Refresh our Git libraries before every build (AC-BUILD-R04).
rem Prefer a conservative update. If it fails, allow Cargo to resolve all
rem dependencies again, rather than maintaining a list of locked transitive crates.
rem Explicit manifest version requirements and Git rev pins still apply.
echo Updating Craft Compositor and Craft NURBS from GitHub...
cargo update -p composecraft-runtime -p craft-nurbs
if errorlevel 1 (
  echo WARNING: Selective update failed. Retrying with full Cargo dependency resolution...
  cargo update
  if errorlevel 1 (
    echo ERROR: Cargo dependency update failed; refusing to build with stale libraries.
    exit /b 1
  )
)

rem Rebuild the AniCraft application and the local workspace crates whose public
rem Rust metadata changes frequently during development.  Cleaning only `anicraft`
rem can leave stale release .rmeta/.rlib files for these path dependencies even
rem though a dev-profile `cargo check` sees the updated sources.  Third-party
rem dependencies remain cached.
echo Source checkout: %CD%
echo Release output: %RELEASE_DIR%\anicraft.exe
echo Cleaning AniCraft release artifacts for app/doc/render/engine/gpu...
cargo clean --release -p anicraft -p anicraft-doc -p anicraft-render -p anicraft-engine -p anicraft-gpu
if errorlevel 1 (
  echo ERROR: Cargo clean failed.
  exit /b 1
)
echo Rebuilding AniCraft release with Python 3.14 and 8 jobs...
"%PYO3_PYTHON%" -c "import os,sys,subprocess,datetime; os.environ['ANICRAFT_BUILD_TIMESTAMP']=datetime.datetime.now().astimezone().isoformat(timespec='seconds'); print('Build stamp:',os.environ['ANICRAFT_BUILD_TIMESTAMP'],flush=True); rc=subprocess.call(['cargo','build','--release','-p','anicraft','--features','python','--jobs','8']); sys.exit(rc)"
if errorlevel 1 (
  echo ERROR: Cargo build failed; refusing to package an old executable.
  exit /b 1
)
if not exist "%RELEASE_DIR%\anicraft.exe" (
  echo ERROR: cargo succeeded, but no EXE was created at "%RELEASE_DIR%\anicraft.exe"
  exit /b 1
)

copy /y "%ANICRAFT_PYTHON_HOME%\python314.dll" "%RELEASE_DIR%\python314.dll" >nul
if errorlevel 1 exit /b 1
if exist "%ANICRAFT_PYTHON_HOME%\python3.dll" copy /y "%ANICRAFT_PYTHON_HOME%\python3.dll" "%RELEASE_DIR%\python3.dll" >nul
>"%RELEASE_DIR%\python314._pth" echo %ANICRAFT_PYTHON_HOME%\Lib
>>"%RELEASE_DIR%\python314._pth" echo %ANICRAFT_PYTHON_HOME%\DLLs
>>"%RELEASE_DIR%\python314._pth" echo %ANICRAFT_PYTHON_HOME%\Lib\site-packages
>>"%RELEASE_DIR%\python314._pth" echo .
>>"%RELEASE_DIR%\python314._pth" echo import site
if not exist "%RELEASE_DIR%\scripts" mkdir "%RELEASE_DIR%\scripts"
xcopy "scripts\*.py" "%RELEASE_DIR%\scripts\" /S /Y /I >nul
if errorlevel 1 (
  echo WARNING: Python source copy failed. Set ANICRAFT_SCRIPTS_DIR to the source scripts folder.
)
if not exist "%ANICRAFT_PYTHON_HOME%\Lib\site-packages\PySide6\__init__.py" (
  echo NOTE: PySide6 was not found in %ANICRAFT_PYTHON_HOME%\Lib\site-packages.
  echo To install: "%PYO3_PYTHON%" -m pip install PySide6
)
for %%F in ("%RELEASE_DIR%\anicraft.exe") do echo New EXE: %%~fF  %%~zF bytes  %%~tF
exit /b 0
