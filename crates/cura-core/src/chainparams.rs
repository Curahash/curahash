//! CuraHash consensus chain parameters, emission schedule & network ports.
//! Fair-launch: 0% team/founder/VC premine; up to 1% (210,000 CURA) capped Mainnet genesis allocation distributed strictly pro-rata to verified Testnet miners.

/// 1 CURA = 100,000,000 mol (8 decimal places).
pub const MOL_PER_CURA: u64 = 100_000_000;
/// Initial max supply phase target: 21,000,000 CURA (followed by 0.5 CURA/block tail emission).
pub const INITIAL_SUPPLY_CAP_CURA: u64 = 21_000_000;
/// Target block time in seconds.
pub const TARGET_BLOCK_TIME_SECS: u64 = 60;
/// Initial block reward: 10 CURA (geometric sum over halvings = ~21.024M CURA before 0.5 CURA tail).
pub const INITIAL_BLOCK_REWARD_MOL: u64 = 10 * MOL_PER_CURA;
pub const MAINNET_CHAIN_ID: u32 = 1;
pub const TESTNET_CHAIN_ID: u32 = 2;
pub const MAX_TXS_PER_BLOCK: usize = 2000;
pub const MAX_FUTURE_BLOCK_TIME_SECS: u64 = 7200;
/// Halving interval: every 1,051,200 blocks (~2 years at 60s/block).
pub const HALVING_INTERVAL: u64 = 1_051_200;
/// Tail emission floor: 0.5 CURA per block forever to keep miners incentivized.
pub const TAIL_EMISSION_MOL: u64 = 50_000_000;
/// Minimum transaction fee: 0.0001 CURA (10,000 mol).
pub const MIN_TX_FEE_MOL: u64 = 10_000;
/// Minimum deposit to submit a new scientific campaign: 100 CURA (50% burned, 50% miner bonus).
pub const MIN_CAMPAIGN_DEPOSIT_MOL: u64 = 100 * MOL_PER_CURA;
/// LWMA difficulty window (blocks).
pub const LWMA_WINDOW: usize = 45;
/// Bech32m human-readable prefix for mainnet addresses.
pub const ADDRESS_HRP: &str = "cura";


/// Fair-launch: zero team/founder/VC premine.
pub const PREMINE_MOL: u64 = 0;
/// Capped Mainnet genesis allocation for verified Testnet miners (1% of 21,000,000 CURA = 210,000 CURA),
/// distributed strictly pro-rata from the announced Testnet snapshot (0% to founders/team/VCs).
pub const TESTNET_REWARD_GENESIS_CAP_CURA: u64 = 210_000;
/// Block height at which strict `header.target_id == active_target_owned(height).target_id` enforcement
/// activates on Testnet (Mainnet enforces it from block 1).
pub const TESTNET_TARGET_ENFORCEMENT_HEIGHT: u64 = 6_500;
/// Default P2P listen port.
pub const DEFAULT_P2P_PORT: u16 = 8350;
/// Default HTTP/RPC/Explorer/Pool port.
pub const DEFAULT_RPC_PORT: u16 = 8352;
/// Standard PoW maturity: received funds require 6 confirmations (~6 min) before spending.
pub const MIN_SPEND_CONFIRMATIONS: u64 = 6;

/// Block subsidy at `height` (in `mol`), with halving every `HALVING_INTERVAL` and `0.5 CURA` tail emission.
pub fn block_reward_mol(height: u64) -> u64 {
    if height == 0 {
        return 0; // Fair launch: 0 pre-mine in genesis block!
    }
    let halvings = (height - 1) / HALVING_INTERVAL;
    if halvings >= 64 {
        return TAIL_EMISSION_MOL;
    }
    let reward = INITIAL_BLOCK_REWARD_MOL >> halvings;
    reward.max(TAIL_EMISSION_MOL)
}

