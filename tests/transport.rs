use std::{net::SocketAddr, process::Stdio, time::Duration};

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
