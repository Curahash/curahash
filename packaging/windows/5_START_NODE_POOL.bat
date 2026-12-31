@echo off
title CuraHash Full Node + Integrated Pool (SOLO / PPLNS)
echo ============================================================
echo   CuraHash (CURA) - Full Node + Built-in Pool (100%% Rust)
echo   Local Explorer & Pool UI: http://127.0.0.1:8352
echo   P2P Sync: port 8350 (auto-connects to seed curahash.be)
echo ============================================================
echo.
if not exist node_data mkdir node_data
cura-node.exe --testnet --data-dir node_data --pool-mode pplns --seed 94.104.195.130:8350
pause
