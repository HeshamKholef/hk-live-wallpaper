@echo off
setlocal
set "DEST=%LOCALAPPDATA%\HKLiveWallpaper"
mkdir "%DEST%" 2>nul
copy /Y "%~dp0HKLiveWallpaper.exe" "%DEST%\HKLiveWallpaper.exe" >nul
copy /Y "%~dp0Uninstall-HKLiveWallpaper.bat" "%DEST%\" >nul 2>nul
powershell -NoProfile -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Desktop')+'\HK Live Wallpaper.lnk'); $s.TargetPath='%DEST%\HKLiveWallpaper.exe'; $s.Arguments='--app'; $s.WorkingDirectory='%DEST%'; $s.Save()"
powershell -NoProfile -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Programs')+'\HK Live Wallpaper.lnk'); $s.TargetPath='%DEST%\HKLiveWallpaper.exe'; $s.Arguments='--app'; $s.WorkingDirectory='%DEST%'; $s.Save()"
echo Installed to %DEST%
echo Desktop + Start Menu shortcut created. Launching...
start "" "%DEST%\HKLiveWallpaper.exe" --app
endlocal
