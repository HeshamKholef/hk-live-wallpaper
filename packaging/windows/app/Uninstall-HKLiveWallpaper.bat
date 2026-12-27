@echo off
setlocal
taskkill /IM HKLiveWallpaper.exe /F >nul 2>nul
reg delete "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v HKLiveWallpaper /f >nul 2>nul
del "%USERPROFILE%\Desktop\HK Live Wallpaper.lnk" >nul 2>nul
del "%APPDATA%\Microsoft\Windows\Start Menu\Programs\HK Live Wallpaper.lnk" >nul 2>nul
rmdir /S /Q "%LOCALAPPDATA%\HKLiveWallpaper" >nul 2>nul
echo HK Live Wallpaper uninstalled. Static wallpaper untouched.
pause
endlocal
