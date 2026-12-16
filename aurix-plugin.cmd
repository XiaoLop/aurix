@echo off
setlocal
set "PYTHONUTF8=1"
uv run --script "%~dp0scripts\aurix_plugin.py" %*
exit /b %errorlevel%
