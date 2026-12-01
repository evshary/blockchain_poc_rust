# 從 TCP 切換到 Zenoh

這一章是通訊延伸練習。沿用 [TCP 快速入門](chapter_1.md) 的五個區塊範例，比較兩種傳輸如何把同一種鏈快照交給觀察節點。

## 切換兩端的通訊方式

按 Ctrl+C 停止兩個節點。先在第一個終端機用 Zenoh 啟動礦工。

```sh
cargo run -- --transport zenoh run-miner --blocks 5 --recipient bob
```

等礦工印出 `Zenoh ready to publish and accept transactions`，再到第二個終端機啟動觀察節點。

```sh
cargo run -- --transport zenoh follow --balance bob
```

兩種方式都預設使用 `127.0.0.1:8080`。需要自訂位址時，礦工加上 `--listen IP:PORT`，觀察節點加上 `--connect IP:PORT`。TCP 觀察節點定期連線取快照。Zenoh 觀察節點連上礦工後訂閱快照，由礦工定期發布。在這一輪，觀察節點仍應同步到高度 5，並印出 `Balance bob: 50`。比對這一輪同高度的雜湊即可，每一輪會重新挖出自己的區塊。

## 同一份快照的兩種傳送方式

| 模式 | 礦工 | 觀察節點 |
| --- | --- | --- |
| TCP socket | 接受連線，讀取一個請求位元組，為快照請求回傳 4 位元組的大端序長度與 JSON，最後關閉連線 | 約每秒開一條連線，依長度讀回完整快照 |
| Zenoh | 每秒發布 JSON 到 `blockchain-poc/v1/chain` | 透過 Zenoh peer 連線訂閱同一個鍵 |

兩種模式都傳送完整的 JSON 區塊陣列。只要礦工還在提供快照，觀察節點就能從創世區塊追到最新高度。將兩側的 `--transport` 一起改成 `tcp` 或 `zenoh`，即可在相同位址和埠上重跑示範。

## 用 Zenoh 重跑簽章交易

重用 [簽章交易章節](transactions.md) 的 Alice 錢包。先停掉目前的節點，然後把該章礦工、觀察節點及送出交易的三條指令都改為 `--transport zenoh`。等待 Bob 的餘額從 0 變成 15。

TCP 透過有長度前綴的訊框送出交易。Zenoh 則把交易資料附在對 `blockchain-poc/v1/transaction` 的查詢上。兩種傳輸最後都把交易交給礦工的同一條接收路徑，等待礦工回覆是否接受排隊。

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
