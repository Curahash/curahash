@echo off
title CuraHash (CURA) GPU / CPU Miner - MolHash-V3
echo ============================================================
echo   CuraHash (CURA) - All-in-One GPU (NVIDIA/AMD/Intel) + CPU
echo   Pool: https://curahash.be (0%% Testnet Fee)
echo   Web Wallet: https://wallet.curahash.be
echo ============================================================
echo.
set "CURA_ADDR="
if exist my_wallet.txt set /p CURA_ADDR=<my_wallet.txt
if "%CURA_ADDR%"=="" (
    echo Paste your CuraHash address (starts with cura1...):
    echo (Create one at https://wallet.curahash.be or run 1_CREATE_WALLET.bat)
    set /p CURA_ADDR=Address: 
    echo %CURA_ADDR%>my_wallet.txt
)
set "WORKER=win-%COMPUTERNAME%"
echo.
echo Mining to: %CURA_ADDR% (worker: %WORKER%)
echo Press Ctrl+C to stop.
echo.
:loop
cura-miner.exe --node https://curahash.be --address "%CURA_ADDR%" --worker "%WORKER%" --backend auto --devices all
echo.
echo Miner exited - restarting in 5 seconds...
timeout /t 5 /nobreak >nul
goto loop
