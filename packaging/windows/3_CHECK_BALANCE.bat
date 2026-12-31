@echo off
title CuraHash Wallet - Check Balance
echo Checking balance via multi-node failover (wallet.curahash.be + curahash.be + peers)...
echo.
if exist wallet.keystore (
    cura-wallet.exe --keystore wallet.keystore --node auto balance
) else (
    echo No wallet.keystore found in this folder.
    echo Run 1_CREATE_WALLET.bat or check your address on https://wallet.curahash.be
)
echo.
pause
