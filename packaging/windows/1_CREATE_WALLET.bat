@echo off
title CuraHash Wallet - Create New Wallet
echo ============================================================
echo   CuraHash (CURA) - Standalone Non-Custodial Wallet
echo   Web Wallet (no install): https://wallet.curahash.be
echo ============================================================
echo.
if exist wallet.keystore (
    echo Existing wallet.keystore detected! Your address:
    cura-wallet.exe --keystore wallet.keystore address
    echo.
    pause
    exit /b 0
)
echo Creating a new 24-word BIP39 encrypted wallet (100%% offline)...
cura-wallet.exe --keystore wallet.keystore new
echo.
echo IMPORTANT: Write your 24 recovery words on paper and keep them offline!
pause
