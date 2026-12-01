# 從 TCP 切換到 Zenoh

本章沿用五個區塊的範例，比較觀察節點如何取得同一種鏈快照。先跑過 [TCP 快速入門](chapter_1.md)。

## 切換兩端的通訊方式

按 Ctrl+C 停止兩個節點。在兩條指令把 `--transport tcp` 改成 `--transport zenoh`，再依同樣順序啟動。

```sh
cargo run -- --transport zenoh run-miner --blocks 5 --recipient bob
```

```sh
cargo run -- --transport zenoh follow --balance bob
```

兩種方式都預設使用 `127.0.0.1:8080`。需要自訂位址時，礦工加上 `--listen IP:PORT`，觀察節點加上 `--connect IP:PORT`。TCP 觀察節點定期連線取快照。Zenoh 觀察節點連上礦工後訂閱快照，由礦工定期發布。兩個模式使用同一套鏈驗證規則，重新跑一輪時，每輪各自驗證自己的區塊與餘額。

## 同一份快照的兩種傳送方式

| 模式 | 礦工 | 觀察節點 |
| --- | --- | --- |
| TCP socket | 接受連線，讀取一個請求位元組，為快照請求回傳 4 位元組的大端序長度與 JSON，最後關閉連線 | 約每秒開一條連線，依長度讀回完整快照 |
| Zenoh | 每秒發布 JSON 到 `blockchain-poc/v1/chain` | 透過 Zenoh peer 連線訂閱同一個鍵 |

兩種模式都傳送完整的 JSON 區塊陣列。只要礦工還在提供快照，觀察節點就能從創世區塊追到最新高度。將兩側的 `--transport` 一起改成 `tcp` 或 `zenoh`，即可在相同位址和埠上重跑示範。

## 在兩台主機上同步

先停止同機範例的礦工與觀察節點。在礦工所在的主機執行下面的指令，讓礦工接受其他主機連線。

```sh
cargo run -- --transport tcp run-miner --listen 0.0.0.0:8080 --recipient bob
```

在另一台主機執行以下指令，並將 `MINER_IP` 換成可連到礦工的 IP。請在可信任的網路執行，並讓兩端能透過指定的 TCP 埠通訊。

```sh
cargo run -- --transport tcp follow --connect MINER_IP:8080 --balance bob
```

要試 Zenoh，就把兩端一起換成 `--transport zenoh`。

比對兩端同高度的雜湊，並確認 Bob 的餘額是該高度乘以 10。暫時中斷網路再恢復時，讓礦工與觀察節點繼續執行。觀察節點重新收到快照後，會追上礦工的高度。

## 程式碼導讀

### 挖礦與通訊如何交換資料

`mine_blocks` 挖出新區塊後，用 `serde_json::to_vec` 將整條鏈轉成 JSON 位元組，再用 `snapshots.send_replace(snapshot)` 更新 Tokio 的 `watch` channel。可以把它理解成兩段程式共用的「最新快照」欄位：挖礦端寫入，通訊端讀取。新值取代舊值，因此觀察節點可能跨過中間的高度，直接同步到收到的較新快照。[main.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/main.rs)

### 切換的程式在哪裡

1. `MinerConnection::bind` 根據 `Transport` 建立 `TcpListener` 或 Zenoh session。`MinerConnection::serve` 使用已開啟的端點提供快照。
2. TCP 分支由觀察節點的 `read_tcp_snapshot` 發起連線並送出快照請求。礦工的 `handle_tcp_request` 讀取請求，再透過 `write_frame` 回傳長度與內容。觀察節點的 `read_frame` 會先檢查長度是否在上限內，再配置記憶體讀取內容。
3. Zenoh 分支由礦工定期發布目前快照。觀察節點在 `follow` 訂閱同一個鍵，用 `recv_async` 等待發布的資料。
4. 兩個分支都將收到的位元組交給 `accept_snapshot`。這裡才把 JSON 還原成 `Blockchain`，交給鏈本身驗證及選擇候選鏈。

從 `follow` 讀起，可以直接對照兩個分支如何取得相同的資料，再找到共用的驗證入口。[connection.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/connection.rs)
