use std::{net::TcpListener, process::Stdio, time::Duration};

use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, BufReader},
    process::Command,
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
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap().to_string();
    drop(socket);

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
