@echo off
title CuraHash Pure Node Daemon (--no-pool)
echo Starting CuraHash pure daemon (--no-pool, JSON-RPC on 127.0.0.1:8352)...
if not exist node_data mkdir node_data
cura-node.exe --testnet --data-dir node_data --no-pool --rpc-addr 127.0.0.1:8352 --seed 94.104.195.130:8350
pause
