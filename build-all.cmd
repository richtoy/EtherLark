@echo off
rem Updates to the latest master and builds the Windows and the Android app into out\. The options are listed in tools\build.ps1.
rem The rest is one line on purpose: the update may replace this file while it runs.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\build.ps1" -Target All %* && exit /b 0 || (pause & exit /b 1)
