use std::{io, net::SocketAddr, time::Duration};

use clap::ValueEnum;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, watch},
    time::{self, MissedTickBehavior},
};

use crate::{blockchain::Blockchain, transaction::Transaction};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const KEY: &str = "blockchain-poc/v1/chain";
const TRANSACTION_KEY: &str = "blockchain-poc/v1/transaction";
const SNAPSHOT_REQUEST: u8 = 0;
const TRANSACTION_REQUEST: u8 = 1;
const MAX_TRANSACTION_BYTES: usize = 1024;
const MAX_SNAPSHOT_BYTES: usize = 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(2);

type SubmissionResult = std::result::Result<(), String>;

pub struct Submission {
    pub transaction: Transaction,
    pub reply: oneshot::Sender<SubmissionResult>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Transport {
    Tcp,
    Zenoh,
}

pub enum MinerConnection {
    Tcp(TcpListener),
    Zenoh(zenoh::Session),
}

impl MinerConnection {
    pub async fn bind(transport: Transport, address: SocketAddr) -> Result<Self> {
        match transport {
            Transport::Tcp => Ok(Self::Tcp(TcpListener::bind(address).await?)),
            Transport::Zenoh => Ok(Self::Zenoh(
                zenoh_session(address, "listen/endpoints").await?,
            )),
        }
    }

    pub async fn serve(
        self,
        snapshots: watch::Receiver<Vec<u8>>,
        submissions: mpsc::Sender<Submission>,
    ) -> Result<()> {
        match self {
            Self::Tcp(listener) => {
                println!("TCP listening on {}", listener.local_addr()?);
                loop {
                    let (mut stream, peer) = listener.accept().await?;
                    if let Err(error) = time::timeout(
                        IO_TIMEOUT,
                        handle_tcp_request(&mut stream, &snapshots, &submissions),
                    )
                    .await
                    .unwrap_or_else(|error| Err(error.into()))
                    {
                        tracing::warn!(%peer, %error, "could not handle TCP request");
                    }
                }
            }
            Self::Zenoh(session) => {
                let publisher = session.declare_publisher(KEY).await?;
                let transactions = session.declare_queryable(TRANSACTION_KEY).await?;
                println!("Zenoh ready to publish and accept transactions");
                let mut interval = snapshot_interval();
                loop {
                    tokio::select! {
                        _ = interval.tick() => {
                            let bytes = snapshots.borrow().clone();
                            publisher.put(bytes).await?;
                        }
                        query = transactions.recv_async() => {
                            let query = query?;
                            let result = match query.payload() {
                                Some(payload) if payload.len() <= MAX_TRANSACTION_BYTES => {
                                    enqueue(&payload.to_bytes(), &submissions).await
                                }
                                _ => Err("missing or oversized transaction".to_owned()),
                            };
                            if let Err(error) = query.reply(TRANSACTION_KEY, serde_json::to_vec(&result)?).await {
                                tracing::warn!(%error, "could not reply to transaction");
                            }
                        }
                    }
                }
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

pub async fn submit(transport: Transport, address: SocketAddr, tx: &Transaction) -> Result<()> {
    let bytes = serde_json::to_vec(tx)?;
    let reply = match transport {
        Transport::Tcp => {
            time::timeout(IO_TIMEOUT, async {
                let mut stream = TcpStream::connect(address).await?;
                stream.write_u8(TRANSACTION_REQUEST).await?;
                write_frame(&mut stream, &bytes).await?;
                read_frame(&mut stream, MAX_TRANSACTION_BYTES).await
            })
            .await??
        }
        Transport::Zenoh => {
            let session = zenoh_session(address, "connect/endpoints").await?;
            let replies = session
                .get(TRANSACTION_KEY)
                .payload(bytes)
                .timeout(IO_TIMEOUT)
                .await?;
            replies
                .recv_async()
                .await
                .map_err(|_| "no miner replied to the transaction")?
                .into_result()
                .map_err(|_| "miner returned a Zenoh query error")?
                .payload()
                .to_bytes()
                .into_owned()
        }
    };
    serde_json::from_slice::<SubmissionResult>(&reply)?.map_err(Into::into)
}

async fn handle_tcp_request(
    stream: &mut TcpStream,
    snapshots: &watch::Receiver<Vec<u8>>,
    submissions: &mpsc::Sender<Submission>,
) -> io::Result<()> {
    let bytes = match stream.read_u8().await? {
        SNAPSHOT_REQUEST => snapshots.borrow().clone(),
        TRANSACTION_REQUEST => {
            let request = read_frame(stream, MAX_TRANSACTION_BYTES).await?;
            serde_json::to_vec(&enqueue(&request, submissions).await)?
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unknown request",
            ))
        }
    };
    write_frame(stream, &bytes).await
}

async fn enqueue(bytes: &[u8], submissions: &mpsc::Sender<Submission>) -> SubmissionResult {
    let transaction = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let (reply, response) = oneshot::channel();
    submissions
        .send(Submission { transaction, reply })
        .await
        .map_err(|_| "miner is unavailable".to_owned())?;
    response
        .await
        .map_err(|_| "miner is unavailable".to_owned())?
}

async fn read_tcp_snapshot(address: SocketAddr) -> io::Result<Vec<u8>> {
    let mut stream = TcpStream::connect(address).await?;
    stream.write_u8(SNAPSHOT_REQUEST).await?;
    read_frame(&mut stream, MAX_SNAPSHOT_BYTES).await
}

async fn write_frame(stream: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(bytes).await
}

async fn read_frame(stream: &mut TcpStream, max_bytes: usize) -> io::Result<Vec<u8>> {
    let len = stream.read_u32().await? as usize;
    if len > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame exceeds size limit",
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

    let previous_height = chain.height();
    match chain.adopt_longer_chain(candidate) {
        Ok(Some(update)) => {
            if update.common_height < previous_height {
                println!("Reorganized after height={}", update.common_height);
            }
        }
        Ok(None) => return,
        Err(error) => {
            tracing::warn!("{error}");
            return;
        }
    }
    println!("Synced height={} hash={}", chain.height(), chain.tip().hash);
    if let Some(address) = balance_address {
        println!("Balance {address}: {}", chain.balance(address));
    }
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::{accept_snapshot, read_tcp_snapshot, MAX_SNAPSHOT_BYTES, SNAPSHOT_REQUEST};
    use crate::blockchain::Blockchain;

    #[test]
    fn adopts_only_a_valid_longer_branch() {
        let mut observer = Blockchain::new();
        let mut miner = Blockchain::new();
        miner.mine_next_block("alice", Some("bob"), Vec::new());
        accept_snapshot(&mut observer, &serde_json::to_vec(&miner).unwrap(), None);
        assert_eq!(observer.height(), 1);
        assert_eq!(observer.balance("bob"), 10);

        let mut fork = Blockchain::new();
        fork.mine_next_block("carol", None, Vec::new());
        accept_snapshot(&mut observer, &serde_json::to_vec(&fork).unwrap(), None);
        assert_eq!(observer.tip().hash, miner.tip().hash);

        fork.mine_next_block("carol", None, Vec::new());
        let mut invalid = serde_json::to_value(&fork).unwrap();
        invalid[2]["hash"] = serde_json::json!("000bad");
        accept_snapshot(&mut observer, &serde_json::to_vec(&invalid).unwrap(), None);
        assert_eq!(observer.tip().hash, miner.tip().hash);

        accept_snapshot(&mut observer, &serde_json::to_vec(&fork).unwrap(), None);
        assert_eq!(observer.height(), 2);
        assert_eq!(observer.tip().hash, fork.tip().hash);
        assert_eq!(observer.balance("bob"), 0);
        assert_eq!(observer.balance("carol"), 100);
    }

    #[tokio::test]
    async fn reads_one_framed_snapshot() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let send = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            assert_eq!(stream.read_u8().await.unwrap(), SNAPSHOT_REQUEST);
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
            assert_eq!(stream.read_u8().await.unwrap(), SNAPSHOT_REQUEST);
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
