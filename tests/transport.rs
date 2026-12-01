use std::{
    fs,
    net::SocketAddr,
    path::PathBuf,
    process::Stdio,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use tokio::{
    io::{self, AsyncBufRead, AsyncBufReadExt, BufReader},
    net::{TcpListener, TcpStream},
    process::Command,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

#[tokio::test]
async fn tcp_syncs_a_late_observer() {
    check_late_observer("tcp").await;
}

#[tokio::test]
async fn zenoh_syncs_a_late_observer() {
    check_late_observer("zenoh").await;
}

async fn check_late_observer(transport: &str) {
    let address = available_address().await.to_string();

    let mut miner = node(transport)
        .args([
            "run-miner",
            "--listen",
            &address,
            "--blocks",
            "2",
            "--recipient",
            "bob",
        ])
        .spawn()
        .unwrap();
    let mut miner_output = BufReader::new(miner.stdout.take().unwrap());
    let mined = wait_for_line(&mut miner_output, "Mined height=2 hash=").await;
    let hash = mined.split_ascii_whitespace().next().unwrap();
    assert!(hash.starts_with("000") && hash.len() == 64);
    let mut observer = node(transport)
        .args(["follow", "--connect", &address, "--balance", "bob"])
        .spawn()
        .unwrap();

    let mut output = BufReader::new(observer.stdout.take().unwrap());
    let synced = wait_for_line(&mut output, "Synced height=2 hash=").await;
    assert_eq!(synced, hash);
    assert_eq!(wait_for_line(&mut output, "Balance bob: ").await, "20");
}

#[tokio::test]
async fn tcp_recovers_from_a_disconnected_link() {
    check_reconnection("tcp").await;
}

#[tokio::test]
async fn zenoh_recovers_from_a_disconnected_link() {
    check_reconnection("zenoh").await;
}

async fn check_reconnection(transport: &str) {
    let address = available_address().await;
    let link = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let link_address = link.local_addr().unwrap();
    let mut proxy = forward_connections(link, address);

    let mut miner = node(transport)
        .args([
            "run-miner",
            "--listen",
            &address.to_string(),
            "--blocks",
            "9",
        ])
        .spawn()
        .unwrap();
    let mut miner_output = BufReader::new(miner.stdout.take().unwrap());
    wait_for_line(&mut miner_output, "Mined height=1 hash=").await;
    let mut observer = node(transport)
        .args(["follow", "--connect", &link_address.to_string()])
        .spawn()
        .unwrap();
    let mut output = BufReader::new(observer.stdout.take().unwrap());
    let early = wait_for_line(&mut output, "Synced height=").await;
    assert!(
        early
            .split_ascii_whitespace()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap()
            < 6
    );

    proxy.abort();
    let _ = (&mut proxy).await;
    wait_for_line(&mut miner_output, "Mined height=6 hash=").await;
    let link = TcpListener::bind(link_address).await.unwrap();
    let reconnected = forward_connections(link, address);
    let final_block = wait_for_line(&mut miner_output, "Mined height=9 hash=").await;
    let synced = wait_for_line(&mut output, "Synced height=9 hash=").await;
    reconnected.abort();
    assert_eq!(synced, final_block.split_ascii_whitespace().next().unwrap());
}

#[tokio::test]
async fn tcp_confirms_a_signed_transfer() {
    check_signed_transfer("tcp").await;
}

#[tokio::test]
async fn zenoh_confirms_a_signed_transfer() {
    check_signed_transfer("zenoh").await;
}

async fn check_signed_transfer(transport: &str) {
    let directory = TestDirectory::new();
    let wallet = node(transport)
        .current_dir(&directory.0)
        .args(["create-wallet", "alice"])
        .output()
        .await
        .unwrap();
    assert!(wallet.status.success());

    let address = available_address().await.to_string();
    let mut miner = node(transport)
        .current_dir(&directory.0)
        .args(["run-miner", "alice", "--listen", &address, "--blocks", "8"])
        .spawn()
        .unwrap();
    let mut miner_output = BufReader::new(miner.stdout.take().unwrap());
    wait_for_line(&mut miner_output, "Mined height=1 hash=").await;

    let mut observer = node(transport)
        .args(["follow", "--connect", &address, "--balance", "bob"])
        .spawn()
        .unwrap();
    let mut output = BufReader::new(observer.stdout.take().unwrap());
    assert_eq!(wait_for_line(&mut output, "Balance bob: ").await, "0");

    let sent = node(transport)
        .current_dir(&directory.0)
        .args([
            "send-transaction",
            "alice",
            "bob",
            "15",
            "1",
            "--connect",
            &address,
        ])
        .output()
        .await
        .unwrap();
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&sent.stdout).trim(),
        "Transaction queued for the next block"
    );
    wait_for_line(&mut output, "Balance bob: 15").await;
}

#[tokio::test]
async fn miner_resumes_from_a_valid_chain_file() {
    let directory = TestDirectory::new();
    let data_file = directory.0.join("chain.json");
    let address = available_address().await.to_string();
    let mut command = node("tcp");
    command.args([
        "run-miner",
        "--listen",
        &address,
        "--blocks",
        "1",
        "--recipient",
        "bob",
        "--data-file",
        data_file.to_str().unwrap(),
    ]);

    let mut miner = command.spawn().unwrap();
    let first = wait_for_line(
        BufReader::new(miner.stdout.take().unwrap()),
        "Mined height=1 hash=",
    )
    .await;
    let first_hash = first.split_ascii_whitespace().next().unwrap();
    miner.kill().await.unwrap();

    let mut miner = command.spawn().unwrap();
    let mut output = BufReader::new(miner.stdout.take().unwrap());
    assert_eq!(
        wait_for_line(&mut output, "Resumed height=1 hash=").await,
        first_hash
    );
    let second = wait_for_line(&mut output, "Mined height=2 hash=").await;
    assert_eq!(
        second.split_ascii_whitespace().nth(1).unwrap(),
        format!("prev_hash={first_hash}")
    );

    let mut observer = node("tcp")
        .args(["follow", "--connect", &address, "--balance", "bob"])
        .spawn()
        .unwrap();
    let mut output = BufReader::new(observer.stdout.take().unwrap());
    wait_for_line(&mut output, "Synced height=2 hash=").await;
    assert_eq!(wait_for_line(&mut output, "Balance bob: ").await, "20");
    miner.kill().await.unwrap();

    fs::write(&data_file, "[]").unwrap();
    let rejected = timeout(Duration::from_secs(3), command.output())
        .await
        .unwrap()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("invalid blockchain"));
    assert_eq!(fs::read_to_string(data_file).unwrap(), "[]");
}

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("blockchain-poc-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn available_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
}

fn forward_connections(listener: TcpListener, target: SocketAddr) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (mut client, _) = accepted.unwrap();
                    connections.spawn(async move {
                        if let Ok(mut server) = TcpStream::connect(target).await {
                            let _ = io::copy_bidirectional(&mut client, &mut server).await;
                        }
                    });
                }
                _ = connections.join_next(), if !connections.is_empty() => {}
            }
        }
    })
}

fn node(transport: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_blockchain_poc"));
    command
        .args(["--transport", transport])
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    command
}

async fn wait_for_line(output: impl AsyncBufRead + Unpin, prefix: &str) -> String {
    let mut lines = output.lines();
    timeout(Duration::from_secs(20), async {
        while let Some(line) = lines.next_line().await.unwrap() {
            if let Some(value) = line.strip_prefix(prefix) {
                return value.to_owned();
            }
        }
        panic!("node exited before printing {prefix}");
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {prefix}"))
}
