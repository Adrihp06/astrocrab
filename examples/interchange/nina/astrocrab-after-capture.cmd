@echo off
rem Example for N.I.N.A.'s "External Script" instruction on Windows. NOT RUN on Windows by us.
rem N.I.N.A. documents that the instruction starts a custom executable file. No argument or placeholder from N.I.N.A. is
rem assumed: give the image as the first argument yourself, or edit WATCH_DIR to the folder the camera writes to.
setlocal
if "%ASTROCRAB%"=="" set ASTROCRAB=astrocrab.exe
if "%ASTROCRAB_OUT_DIR%"=="" set ASTROCRAB_OUT_DIR=%USERPROFILE%\astrocrab-marks
set WATCH_DIR=%USERPROFILE%\Pictures\NINA
set IMAGE=%~1
if "%IMAGE%"=="" for /f "delims=" %%F in ('dir /b /o-d "%WATCH_DIR%\*.fits" 2^>nul') do if not defined IMAGE set IMAGE=%WATCH_DIR%\%%F
if "%IMAGE%"=="" (echo astrocrab: no FITS image to mark 1>&2 & exit /b 1)
if not exist "%ASTROCRAB_OUT_DIR%" mkdir "%ASTROCRAB_OUT_DIR%"
"%ASTROCRAB%" annotate "%IMAGE%" --offline --png "%ASTROCRAB_OUT_DIR%\marks.png" --ds9 "%ASTROCRAB_OUT_DIR%\marks.reg" --siril "%ASTROCRAB_OUT_DIR%\marks.siril.csv" --votable "%ASTROCRAB_OUT_DIR%\marks.vot"
exit /b %ERRORLEVEL%
