@echo off
rem Updates to the latest master and makes the files for a release on GitHub in out\release\. The options are listed in tools\build.ps1.
rem The rest is one line on purpose: the update may replace this file while it runs.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\build.ps1" -Target All -Release %* && exit /b 0 || (pause & exit /b 1)
