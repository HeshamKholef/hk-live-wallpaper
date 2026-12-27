@echo off
setlocal
rem HK Live Wallpaper v6 - CLEAN REPLACE of the old ugly app-test install.
rem Keeps: E:\HKMedia\LiveWallpaper library (never touched) and
rem        %APPDATA%\HKLiveWallpaper\config.txt (folder/last/pause settings).
rem Removes: old running app, old install dir, old Desktop + Start Menu
rem          shortcuts, old autostart entry (re-enable inside v6 if wanted).
set "DEST=%LOCALAPPDATA%\HKLiveWallpaper"
set "CFG=%APPDATA%\HKLiveWallpaper\config.txt"
set "CFGBAK=%TEMP%\HKLiveWallpaper-config-backup.txt"
echo Replacing old HK Live Wallpaper with v6...
taskkill /IM HKLiveWallpaper.exe /F >nul 2>nul
taskkill /IM hk-daemon.exe /F >nul 2>nul
timeout /t 1 /nobreak >nul
if exist "%CFG%" copy /Y "%CFG%" "%CFGBAK%" >nul
reg delete "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v HKLiveWallpaper /f >nul 2>nul
powershell -NoProfile -Command "Remove-Item -Force -ErrorAction SilentlyContinue ([Environment]::GetFolderPath('Desktop')+'\HK Live Wallpaper.lnk'); Remove-Item -Force -ErrorAction SilentlyContinue ([Environment]::GetFolderPath('Programs')+'\HK Live Wallpaper.lnk'); Remove-Item -Force -ErrorAction SilentlyContinue ($env:USERPROFILE+'\Desktop\HK Live Wallpaper.lnk'); Remove-Item -Force -ErrorAction SilentlyContinue ($env:APPDATA+'\Microsoft\Windows\Start Menu\Programs\HK Live Wallpaper.lnk')"
rmdir /S /Q "%DEST%" >nul 2>nul
mkdir "%DEST%" 2>nul
copy /Y "%~dp0HKLiveWallpaper.exe" "%DEST%\HKLiveWallpaper.exe" >nul
copy /Y "%~dp0Uninstall-HKLiveWallpaper.bat" "%DEST%\" >nul 2>nul
copy /Y "%~dp0README.txt" "%DEST%\" >nul 2>nul
copy /Y "%~dp0HKLiveWallpaper.ico" "%DEST%\HKLiveWallpaper.ico" >nul
if exist "%CFGBAK%" (
  mkdir "%APPDATA%\HKLiveWallpaper" 2>nul
  copy /Y "%CFGBAK%" "%CFG%" >nul
  del "%CFGBAK%" >nul 2>nul
  echo Config restored - your library folder and settings kept.
)
powershell -NoProfile -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Desktop')+'\HK Live Wallpaper.lnk'); $s.TargetPath='%DEST%\HKLiveWallpaper.exe'; $s.Arguments='--app'; $s.WorkingDirectory='%DEST%'; $s.IconLocation='%DEST%\HKLiveWallpaper.ico,0'; $s.Save(); $s2=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Programs')+'\HK Live Wallpaper.lnk'); $s2.TargetPath='%DEST%\HKLiveWallpaper.exe'; $s2.Arguments='--app'; $s2.WorkingDirectory='%DEST%'; $s2.IconLocation='%DEST%\HKLiveWallpaper.ico,0'; $s2.Save()"
powershell -NoProfile -Command "if(Test-Path ([Environment]::GetFolderPath('Desktop')+'\HK Live Wallpaper.lnk')){'Desktop shortcut: OK'}else{'Desktop shortcut: MISSING'}; if(Test-Path ([Environment]::GetFolderPath('Programs')+'\HK Live Wallpaper.lnk')){'Start Menu shortcut: OK'}else{'Start Menu shortcut: MISSING'}; if(Test-Path '%DEST%\HKLiveWallpaper.exe'){'v6 exe installed: OK'}else{'v6 exe: MISSING'}; if(Test-Path '%DEST%\HKLiveWallpaper.ico'){'H icon installed: OK'}else{'H icon: MISSING'}"
echo Old version removed. v6 installed to %DEST%
echo Autostart was cleaned - turn on "Start with Windows" inside the app if you want it.
echo Launching v6...
start "" "%DEST%\HKLiveWallpaper.exe" --app
endlocal
