@echo off
setlocal
rem Removes app + Desktop/Start shortcuts + autostart. Verifies each.
rem Keeps E:\HKMedia\LiveWallpaper library and config (delete manually if wanted).
taskkill /IM HKLiveWallpaper.exe /F >nul 2>nul
taskkill /IM hk-daemon.exe /F >nul 2>nul
timeout /t 1 /nobreak >nul
reg delete "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v HKLiveWallpaper /f >nul 2>nul
powershell -NoProfile -Command "Remove-Item -Force -ErrorAction SilentlyContinue ([Environment]::GetFolderPath('Desktop')+'\HK Live Wallpaper.lnk'); Remove-Item -Force -ErrorAction SilentlyContinue ([Environment]::GetFolderPath('Programs')+'\HK Live Wallpaper.lnk'); Remove-Item -Force -ErrorAction SilentlyContinue ($env:USERPROFILE+'\Desktop\HK Live Wallpaper.lnk'); Remove-Item -Force -ErrorAction SilentlyContinue ($env:APPDATA+'\Microsoft\Windows\Start Menu\Programs\HK Live Wallpaper.lnk')"
rmdir /S /Q "%LOCALAPPDATA%\HKLiveWallpaper" >nul 2>nul
powershell -NoProfile -Command "if(Test-Path ([Environment]::GetFolderPath('Desktop')+'\HK Live Wallpaper.lnk')){'Desktop shortcut: STILL THERE'}else{'Desktop shortcut: removed OK'}; if(Test-Path ([Environment]::GetFolderPath('Programs')+'\HK Live Wallpaper.lnk')){'Start Menu shortcut: STILL THERE'}else{'Start Menu shortcut: removed OK'}; if(Test-Path ($env:LOCALAPPDATA+'\HKLiveWallpaper')){'Install dir: STILL THERE'}else{'Install dir: removed OK'}"
echo HK Live Wallpaper uninstalled. Library E:\HKMedia\LiveWallpaper and config kept.
pause
endlocal
