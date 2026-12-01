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
    process::{Child, Command},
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
    let listen = miner_listen_address(transport).await;

    let mut miner = node(transport)
        .args([
            "run-miner",
            "--listen",
            &listen.to_string(),
            "--blocks",
            "2",
            "--recipient",
            "bob",
        ])
        .spawn()
        .unwrap();
    let mut miner_output = BufReader::new(miner.stdout.take().unwrap());
    let address = bound_miner_address(listen, &mut miner_output)
        .await
        .to_string();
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
    let link = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let link_address = link.local_addr().unwrap();
    let listen = miner_listen_address(transport).await;

    let mut miner = node(transport)
        .args([
            "run-miner",
            "--listen",
            &listen.to_string(),
            "--blocks",
            "9",
        ])
        .spawn()
        .unwrap();
    let mut miner_output = BufReader::new(miner.stdout.take().unwrap());
    let address = bound_miner_address(listen, &mut miner_output).await;
    let mut proxy = forward_connections(link, address);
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

    let listen = miner_listen_address(transport).await;
    let mut miner = node(transport)
        .current_dir(&directory.0)
        .args([
            "run-miner",
            "alice",
            "--listen",
            &listen.to_string(),
            "--blocks",
            "8",
        ])
        .spawn()
        .unwrap();
    let mut miner_output = BufReader::new(miner.stdout.take().unwrap());
    let address = bound_miner_address(listen, &mut miner_output)
        .await
        .to_string();
    wait_for_line(&mut miner_output, "Mined height=1 hash=").await;

    let mut observer = node(transport)
        .args(["follow", "--connect", &address, "--balance", "bob"])
        .spawn()
        .unwrap();
    let mut output = BufReader::new(observer.stdout.take().unwrap());
    assert_eq!(wait_for_line(&mut output, "Balance bob: ").await, "0");

    let send = |sequence: &str| {
        let mut command = node(transport);
        command.current_dir(&directory.0).args([
            "send-transaction",
            "alice",
            "bob",
            "15",
            sequence,
            "--connect",
            &address,
        ]);
        command
    };
    let rejected = send("2").output().await.unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("unexpected transaction sequence"));

    let sent = send("1").output().await.unwrap();
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&sent.stdout).trim(),
        "Transaction queued for the next block"
    );
    assert!(wait_for_line(&mut output, "Balance bob: 15")
        .await
        .is_empty());
}

#[tokio::test]
async fn creating_a_wallet_twice_preserves_the_original_file() {
    let directory = TestDirectory::new();
    let mut create = node("tcp");
    create
        .current_dir(&directory.0)
        .args(["create-wallet", "alice"]);
    assert!(create.output().await.unwrap().status.success());

    let path = directory.0.join("alice.json");
    let original = fs::read(&path).unwrap();
    let duplicate = create.output().await.unwrap();
    assert!(!duplicate.status.success());
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("already exists"));
    assert!(
        fs::read(path).unwrap() == original,
        "the wallet file changed"
    );
}

#[tokio::test]
async fn missing_and_invalid_wallets_report_actionable_errors() {
    let directory = TestDirectory::new();
    let send = || {
        let mut command = node("tcp");
        command
            .current_dir(&directory.0)
            .args(["send-transaction", "alice", "bob", "15", "1"]);
        command
    };

    let missing = send().output().await.unwrap();
    assert!(!missing.status.success());
    let error = String::from_utf8_lossy(&missing.stderr);
    assert!(error.contains("wallet alice.json not found"));
    assert!(error.contains("create-wallet alice"));
    assert!(!error.contains("panicked"));

    fs::write(
        directory.0.join("alice.json"),
        r#"{
        "name": "alice", "address": "alice", "public_key_hex": "", "private_key_hex": "broken"
    }"#,
    )
    .unwrap();
    let corrupt = send().output().await.unwrap();
    assert!(!corrupt.status.success());
    let error = String::from_utf8_lossy(&corrupt.stderr);
    assert!(error.contains("invalid wallet alice.json"));
    assert!(error.contains("invalid private key encoding or length"));
    assert!(!error.contains("panicked"));
}

#[tokio::test]
async fn listing_wallets_skips_json_directories_and_chain_snapshots() {
    let directory = TestDirectory::new();
    fs::create_dir(directory.0.join("examples.json")).unwrap();
    fs::write(directory.0.join("chain.json"), "[]").unwrap();
    assert!(node("tcp")
        .current_dir(&directory.0)
        .args(["create-wallet", "alice"])
        .output()
        .await
        .unwrap()
        .status
        .success());

    let listed = node("tcp")
        .current_dir(&directory.0)
        .arg("list-wallet")
        .output()
        .await
        .unwrap();
    assert!(listed.status.success());
    let wallets = String::from_utf8_lossy(&listed.stdout);
    assert_eq!(
        wallets
            .lines()
            .filter(|line| line.starts_with("Account: "))
            .collect::<Vec<_>>(),
        ["Account: alice"]
    );
}

#[tokio::test]
async fn miner_resumes_from_a_valid_chain_file() {
    let directory = TestDirectory::new();
    let data_file = directory.0.join("chain.json");
    let mut command = node("tcp");
    command.args([
        "run-miner",
        "--listen",
        "127.0.0.1:0",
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
    let address = wait_for_line(&mut output, "TCP listening on ").await;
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

#[tokio::test]
async fn miner_requeues_a_transfer_from_an_abandoned_branch() {
    let directory = TestDirectory::new();
    assert!(node("tcp")
        .current_dir(&directory.0)
        .args(["create-wallet", "alice"])
        .output()
        .await
        .unwrap()
        .status
        .success());

    let mut shared = start_branch(&directory, "127.0.0.1:0", "a.json", "1");
    wait_for_line(
        BufReader::new(shared.stdout.take().unwrap()),
        "Mined height=1 hash=",
    )
    .await;
    shared.kill().await.unwrap();
    fs::copy(directory.0.join("a.json"), directory.0.join("b.json")).unwrap();

    let mut first = start_branch(&directory, "127.0.0.1:0", "a.json", "3");
    let mut first_output = BufReader::new(first.stdout.take().unwrap());
    let address = wait_for_line(&mut first_output, "TCP listening on ").await;
    let sent = node("tcp")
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
    wait_for_line(&mut first_output, "Mined height=4 hash=").await;

    let mut observer = node("tcp")
        .args(["follow", "--connect", &address, "--balance", "bob"])
        .spawn()
        .unwrap();
    let mut observation = BufReader::new(observer.stdout.take().unwrap());
    wait_for_line(&mut observation, "Synced height=4 hash=").await;
    assert_eq!(wait_for_line(&mut observation, "Balance bob: ").await, "15");
    let mut second = start_branch(&directory, "127.0.0.1:0", "b.json", "4");
    let other_tip = wait_for_line(
        BufReader::new(second.stdout.take().unwrap()),
        "Mined height=5 hash=",
    )
    .await;
    second.kill().await.unwrap();

    let original_chain = fs::read(directory.0.join("a.json")).unwrap();
    let occupied = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let occupied_address = occupied.local_addr().unwrap().to_string();
    for transport in ["tcp", "zenoh"] {
        let failed = timeout(
            Duration::from_secs(5),
            node(transport)
                .current_dir(&directory.0)
                .args([
                    "run-miner",
                    "alice",
                    "--listen",
                    &occupied_address,
                    "--blocks",
                    "1",
                    "--data-file",
                    "a.json",
                    "--adopt-chain",
                    "b.json",
                ])
                .output(),
        )
        .await
        .expect("miner should exit when the listen port is occupied")
        .unwrap();
        assert!(
            !failed.status.success(),
            "{transport} started on an occupied port"
        );
        assert_eq!(
            fs::read(directory.0.join("a.json")).unwrap(),
            original_chain
        );
    }

    first.kill().await.unwrap();
    let mut adopted = node("tcp")
        .current_dir(&directory.0)
        .args([
            "run-miner",
            "alice",
            "--listen",
            &address,
            "--blocks",
            "1",
            "--data-file",
            "a.json",
            "--adopt-chain",
            "b.json",
        ])
        .spawn()
        .unwrap();
    let mut adopted_output = BufReader::new(adopted.stdout.take().unwrap());
    let hash = other_tip.split_ascii_whitespace().next().unwrap();
    assert_eq!(
        wait_for_line(&mut adopted_output, "Adopted height=5 hash=").await,
        format!("{hash} common_height=1 requeued=1")
    );
    assert_eq!(
        wait_for_line(&mut observation, "Reorganized after height=").await,
        "1"
    );
    wait_for_line(&mut observation, "Synced height=6 hash=").await;
    assert_eq!(wait_for_line(&mut observation, "Balance bob: ").await, "15");
}

fn start_branch(directory: &TestDirectory, address: &str, snapshot: &str, blocks: &str) -> Child {
    node("tcp")
        .current_dir(&directory.0)
        .args([
            "run-miner",
            "alice",
            "--listen",
            address,
            "--blocks",
            blocks,
            "--data-file",
            snapshot,
        ])
        .spawn()
        .unwrap()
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

async fn miner_listen_address(transport: &str) -> SocketAddr {
    if transport == "tcp" {
        return "127.0.0.1:0".parse().unwrap();
    }

    TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
}

async fn bound_miner_address(listen: SocketAddr, output: impl AsyncBufRead + Unpin) -> SocketAddr {
    if listen.port() == 0 {
        wait_for_line(output, "TCP listening on ")
            .await
            .parse()
            .unwrap()
    } else {
        listen
    }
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
