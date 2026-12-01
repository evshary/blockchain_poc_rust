mod account;
mod blockchain;
mod connection;
mod consensus;
mod storage;
mod transaction;

use std::{net::SocketAddr, path::PathBuf, process::ExitCode};

use account::AccountManager;
use blockchain::{Blockchain, MAX_MINED_BLOCKS};
use clap::{Parser, Subcommand};
use connection::{MinerConnection, Result, Submission, Transport};
use tokio::{
    sync::{mpsc, watch},
    time::{self, Duration, MissedTickBehavior},
};
use transaction::{valid_address, Transaction};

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
        /// Number of new blocks to mine.
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_MINED_BLOCKS)))]
        blocks: u32,
        /// Include a demo transfer of 10 units to this address in every block.
        #[arg(long)]
        recipient: Option<String>,
        /// Save confirmed blocks here and resume from this file if it exists.
        #[arg(long)]
        data_file: Option<PathBuf>,
        /// Begin by adopting a longer chain from this snapshot.
        #[arg(long, requires = "data_file")]
        adopt_chain: Option<PathBuf>,
    },
    /// Sign a transfer with a local wallet and submit it to the miner.
    SendTransaction {
        account: String,
        recipient: String,
        amount: u64,
        /// First transfer from a wallet uses 1, then 2, and so on.
        sequence: u64,
        #[arg(short, long, default_value = "127.0.0.1:8080")]
        connect: SocketAddr,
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
async fn main() -> ExitCode {
    tracing_subscriber::fmt::init();
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Cli) -> Result<()> {
    match args.command {
        Commands::ListWallet => AccountManager::print_accounts()?,
        Commands::CreateWallet { account } => {
            let account = AccountManager::create_account(account)?;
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
            data_file,
            adopt_chain,
        } => {
            let miner = match account {
                Some(name) => AccountManager::load_account(&name)?.address,
                None => "alice".to_owned(),
            };
            check_address(&miner)?;
            if let Some(address) = &recipient {
                check_address(address)?;
            }

            let mut mining = MiningState {
                chain: match data_file.as_deref() {
                    Some(path) => storage::load_or_create(path)?,
                    None => Blockchain::new(),
                },
                pending: Vec::new(),
                data_file,
            };
            let update = match adopt_chain {
                Some(path) => {
                    let candidate = storage::load(&path)?;
                    let update = mining
                        .chain
                        .adopt_longer_chain(candidate)?
                        .ok_or("candidate chain must be longer than the local chain")?;
                    for tx in update.orphaned_transactions {
                        if let Err(error) = mining.chain.queue_transaction(&mut mining.pending, tx)
                        {
                            tracing::debug!(%error, "orphaned transaction could not be requeued");
                        }
                    }
                    Some(update.common_height)
                }
                None => None,
            };
            if mining.chain.height() + blocks as usize > MAX_MINED_BLOCKS as usize {
                return Err(format!(
                    "chain height plus new blocks cannot exceed {MAX_MINED_BLOCKS}"
                )
                .into());
            }
            let connection = MinerConnection::bind(args.transport, listen).await?;
            let initial_snapshot = serde_json::to_vec(&mining.chain)?;
            if let Some(common_height) = update {
                mining.save(&initial_snapshot)?;
                println!(
                    "Adopted height={} hash={} common_height={common_height} requeued={}",
                    mining.chain.height(),
                    mining.chain.tip().hash,
                    mining.pending.len()
                );
            } else if mining.chain.height() > 0 {
                println!(
                    "Resumed height={} hash={}",
                    mining.chain.height(),
                    mining.chain.tip().hash
                );
            }
            let (sender, snapshots) = watch::channel(initial_snapshot);
            let (submissions, requests) = mpsc::channel(8);
            tokio::try_join!(
                connection.serve(snapshots, submissions),
                mine_blocks(
                    mining,
                    &miner,
                    recipient.as_deref(),
                    blocks,
                    sender,
                    requests,
                ),
            )?;
        }
        Commands::SendTransaction {
            account,
            recipient,
            amount,
            sequence,
            connect,
        } => {
            check_address(&recipient)?;
            let wallet = AccountManager::load_account(&account)?;
            let tx = Transaction::signed(&wallet, &recipient, amount, sequence);
            connection::submit(args.transport, connect, &tx).await?;
            println!("Transaction queued for the next block");
        }
        Commands::Follow { connect, balance } => {
            connection::follow(args.transport, connect, balance.as_deref()).await?;
        }
    }
    Ok(())
}

struct MiningState {
    chain: Blockchain,
    pending: Vec<Transaction>,
    data_file: Option<PathBuf>,
}

impl MiningState {
    fn save(&self, snapshot: &[u8]) -> Result<()> {
        if let Some(path) = &self.data_file {
            storage::save(path, snapshot)
                .map_err(|error| format!("cannot save {}: {error}", path.display()))?;
        }
        Ok(())
    }
}

async fn mine_blocks(
    mut mining: MiningState,
    miner: &str,
    recipient: Option<&str>,
    count: u32,
    snapshots: watch::Sender<Vec<u8>>,
    mut submissions: mpsc::Receiver<Submission>,
) -> Result<()> {
    let delay = Duration::from_secs(1);
    let mut interval = time::interval_at(time::Instant::now() + delay, delay);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut remaining = count;

    loop {
        tokio::select! {
            _ = interval.tick(), if remaining > 0 => {
                mining.chain.mine_next_block(miner, recipient, std::mem::take(&mut mining.pending));
                remaining -= 1;
                let snapshot = serde_json::to_vec(&mining.chain)?;
                mining.save(&snapshot)?;
                snapshots.send_replace(snapshot);

                let block = mining.chain.tip();
                println!(
                    "Mined height={} hash={} prev_hash={} nonce={}",
                    mining.chain.height(), block.hash, block.prev_hash, block.nonce
                );
            }
            submission = submissions.recv() => {
                let Some(submission) = submission else {
                    return Ok(());
                };
                let result = if remaining > 0 {
                    mining.chain.queue_transaction(&mut mining.pending, submission.transaction)
                } else {
                    Err("miner has finished mining")
                };
                let _ = submission.reply.send(result.map_err(str::to_owned));
            }
        }
    }
}

fn check_address(address: &str) -> Result<()> {
    if !valid_address(address) {
        return Err("demo addresses must contain 1–128 ASCII letters or digits".into());
    }
    Ok(())
}
