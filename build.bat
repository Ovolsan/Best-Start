@echo off
chcp 65001 >nul
rem Сборка Best Start в один щелчок: нужен Rust (https://rustup.rs).
cd /d "%~dp0"
where cargo >nul 2>nul
if errorlevel 1 (
  echo Не найден Rust. Установите его с https://rustup.rs и запустите этот файл снова.
  pause
  exit /b 1
)
cargo build --release
if errorlevel 1 (
  echo Сборка не удалась, текст ошибки выше.
  pause
  exit /b 1
)
if not exist dist mkdir dist
copy /y "target\release\BestStart.exe" "dist\BestStart.exe" >nul
echo Готово: dist\BestStart.exe
pause
