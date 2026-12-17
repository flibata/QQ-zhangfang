@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\build.ps1" -Edition main
if errorlevel 1 pause
