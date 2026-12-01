use std::{io, net::SocketAddr, time::Duration};

use clap::ValueEnum;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{self, MissedTickBehavior},
};

use crate::blockchain::Blockchain;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const KEY: &str = "blockchain-poc/v1/chain";
const MAX_SNAPSHOT_BYTES: usize = 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, ValueEnum)]
pub enum Transport {
    Tcp,
    Zenoh,
}

pub async fn serve(
    transport: Transport,
    address: SocketAddr,
    snapshots: watch::Receiver<Vec<u8>>,
) -> Result<()> {
    match transport {
        Transport::Tcp => {
            let listener = TcpListener::bind(address).await?;
            println!("TCP listening on {address}");
            loop {
                let (mut stream, peer) = listener.accept().await?;
                let bytes = snapshots.borrow().clone();
                if let Err(error) = time::timeout(IO_TIMEOUT, async {
                    stream.write_u32(bytes.len() as u32).await?;
                    stream.write_all(&bytes).await
                })
                .await
                .unwrap_or_else(|error| Err(error.into()))
                {
                    tracing::warn!(%peer, %error, "could not send snapshot");
                }
            }
        }
        Transport::Zenoh => {
            let session = zenoh_session(address, "listen/endpoints").await?;
            let publisher = session.declare_publisher(KEY).await?;
            println!("Zenoh listening on tcp/{address}");
            let mut interval = snapshot_interval();
            loop {
                interval.tick().await;
                let bytes = snapshots.borrow().clone();
                publisher.put(bytes).await?;
            }
        }
    }
}

pub async fn follow(
    transport: Transport,
    address: SocketAddr,
    balance_address: Option<&str>,
) -> Result<()> {
    let mut chain = Blockchain::new();
    match transport {
        Transport::Tcp => {
            let mut interval = snapshot_interval();
            loop {
                interval.tick().await;
                match time::timeout(IO_TIMEOUT, read_tcp_snapshot(address)).await {
                    Ok(Ok(bytes)) => accept_snapshot(&mut chain, &bytes, balance_address),
                    Ok(Err(error)) => tracing::warn!(%error, "could not receive TCP snapshot"),
                    Err(error) => tracing::warn!(%error, "TCP snapshot timed out"),
                }
            }
        }
        Transport::Zenoh => {
            let session = zenoh_session(address, "connect/endpoints").await?;
            let subscriber = session.declare_subscriber(KEY).await?;
            loop {
                let sample = subscriber.recv_async().await?;
                if sample.payload().len() <= MAX_SNAPSHOT_BYTES {
                    let bytes = sample.payload().to_bytes();
                    accept_snapshot(&mut chain, &bytes, balance_address);
                } else {
                    tracing::warn!("Zenoh snapshot exceeds size limit");
                }
            }
        }
    }
}

async fn read_tcp_snapshot(address: SocketAddr) -> io::Result<Vec<u8>> {
    let mut stream = TcpStream::connect(address).await?;
    let len = stream.read_u32().await? as usize;
    if len > MAX_SNAPSHOT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "snapshot exceeds size limit",
        ));
    }

    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    Ok(bytes)
}

async fn zenoh_session(address: SocketAddr, endpoints_key: &str) -> Result<zenoh::Session> {
    let mut config = zenoh::Config::default();
    config.insert_json5("mode", "\"peer\"")?;
    config.insert_json5("scouting/multicast/enabled", "false")?;
    config.insert_json5("scouting/gossip/enabled", "false")?;
    config.insert_json5(
        endpoints_key,
        &serde_json::to_string(&[format!("tcp/{address}")])?,
    )?;
    zenoh::open(config).await
}

fn snapshot_interval() -> time::Interval {
    let mut interval = time::interval(Duration::from_secs(1));
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    interval
}

fn accept_snapshot(chain: &mut Blockchain, bytes: &[u8], balance_address: Option<&str>) {
    let candidate = match serde_json::from_slice::<Blockchain>(bytes) {
        Ok(candidate) => candidate,
        Err(error) => {
            tracing::warn!(%error, "could not decode chain snapshot");
            return;
        }
    };

    if !candidate.extends(chain) {
        return;
    }
    if !candidate.validate() {
        tracing::warn!("invalid chain snapshot");
        return;
    }

    *chain = candidate;
    println!("Synced height={} hash={}", chain.height(), chain.tip().hash);
    if let Some(address) = balance_address {
        println!("Balance {address}: {}", chain.balance(address));
    }
}

#[cfg(test)]
mod tests {
    use tokio::{io::AsyncWriteExt, net::TcpListener};

    use super::{accept_snapshot, read_tcp_snapshot, MAX_SNAPSHOT_BYTES};
    use crate::blockchain::Blockchain;

    #[test]
    fn accepts_only_valid_extensions() {
        let mut observer = Blockchain::new();
        let mut miner = Blockchain::new();
        miner.mine_next_block("alice", Some("bob"));
        accept_snapshot(&mut observer, &serde_json::to_vec(&miner).unwrap(), None);
        assert_eq!(observer.height(), 1);
        assert_eq!(observer.balance("bob"), 10);

        let mut fork = Blockchain::new();
        fork.mine_next_block("carol", None);
        fork.mine_next_block("carol", None);
        assert!(fork.validate());
        accept_snapshot(&mut observer, &serde_json::to_vec(&fork).unwrap(), None);
        assert_eq!(observer.tip().hash, miner.tip().hash);

        miner.mine_next_block("alice", None);
        let mut invalid = serde_json::to_value(&miner).unwrap();
        invalid[2]["hash"] = serde_json::json!("000bad");
        accept_snapshot(&mut observer, &serde_json::to_vec(&invalid).unwrap(), None);
        assert_eq!(observer.height(), 1);

        accept_snapshot(&mut observer, &serde_json::to_vec(&miner).unwrap(), None);
        assert_eq!(observer.height(), 2);
        assert_eq!(observer.tip().hash, miner.tip().hash);
    }

    #[tokio::test]
    async fn reads_one_framed_snapshot() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let send = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.write_u32(2).await.unwrap();
            stream.write_all(b"[]").await.unwrap();
        };

        let ((), received) = tokio::join!(send, read_tcp_snapshot(address));
        assert_eq!(received.unwrap(), b"[]");
    }

    #[tokio::test]
    async fn rejects_oversized_tcp_frame_before_reading_body() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let send = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream
                .write_u32(MAX_SNAPSHOT_BYTES as u32 + 1)
                .await
                .unwrap();
        };

        let ((), received) = tokio::join!(send, read_tcp_snapshot(address));
        assert_eq!(
            received.unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
}
