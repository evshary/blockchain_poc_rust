mod account;
mod blockchain;
mod connection;
mod consensus;

use std::net::SocketAddr;

use account::AccountManager;
use blockchain::{valid_address, Blockchain, MAX_MINED_BLOCKS};
use clap::{Parser, Subcommand};
use connection::{Result, Transport};
use tokio::{
    sync::watch::{self, Sender},
    time::{self, Duration},
};

/// Simulate a proof-of-work blockchain with a miner and observing nodes.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Network transport for the miner or observer.
    #[arg(long, global = true, value_enum, default_value = "tcp")]
    transport: Transport,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List wallets in the current directory.
    ListWallet,
    /// Create a wallet in the current directory.
    CreateWallet { account: String },
    /// Mine demo blocks and serve the resulting chain until stopped.
    RunMiner {
        /// Optional wallet name. Uses the demo address alice when omitted.
        account: Option<String>,
        #[arg(short, long, default_value = "127.0.0.1:8080")]
        listen: SocketAddr,
        /// Number of blocks to mine after genesis.
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_MINED_BLOCKS)))]
        blocks: u32,
        /// Include a demo transfer of 10 units to this address in every block.
        #[arg(long)]
        recipient: Option<String>,
    },
    /// Receive and validate the miner's chain.
    Follow {
        #[arg(short, long, default_value = "127.0.0.1:8080")]
        connect: SocketAddr,
        /// Display this address's confirmed balance whenever the chain grows.
        #[arg(long)]
        balance: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    let args = Cli::parse();

    match args.command {
        Commands::ListWallet => AccountManager::print_accounts(),
        Commands::CreateWallet { account } => {
            let account = AccountManager::create_account(account);
            println!(
                "Account {} is created. Address: {}",
                account.name, account.address
            );
        }
        Commands::RunMiner {
            account,
            listen,
            blocks,
            recipient,
        } => {
            let miner = account.map_or_else(
                || "alice".to_owned(),
                |name| AccountManager::load_account(name).address,
            );
            check_address(&miner)?;
            if let Some(address) = &recipient {
                check_address(address)?;
            }

            let chain = Blockchain::new();
            let (sender, snapshots) = watch::channel(serde_json::to_vec(&chain)?);
            tokio::try_join!(
                connection::serve(args.transport, listen, snapshots),
                mine_blocks(chain, &miner, recipient.as_deref(), blocks, sender),
            )?;
        }
        Commands::Follow { connect, balance } => {
            connection::follow(args.transport, connect, balance.as_deref()).await?;
        }
    }
    Ok(())
}

async fn mine_blocks(
    mut chain: Blockchain,
    miner: &str,
    recipient: Option<&str>,
    count: u32,
    snapshots: Sender<Vec<u8>>,
) -> Result<()> {
    for _ in 0..count {
        time::sleep(Duration::from_secs(1)).await;
        chain.mine_next_block(miner, recipient);
        snapshots.send_replace(serde_json::to_vec(&chain)?);

        let block = chain.tip();
        println!(
            "Mined height={} hash={} prev_hash={} nonce={}",
            chain.height(),
            block.hash,
            block.prev_hash,
            block.nonce
        );
    }
    Ok(())
}

fn check_address(address: &str) -> Result<()> {
    if !valid_address(address) {
        return Err("demo addresses must contain 1–128 ASCII letters or digits".into());
    }
    Ok(())
}
