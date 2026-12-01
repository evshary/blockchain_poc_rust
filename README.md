# Rust 區塊鏈模擬

用一個礦工和一個觀察節點，看看交易怎麼進入區塊、區塊怎麼接成鏈，以及另一台節點怎麼驗證收到的資料。以下指令使用示範地址 `alice` 和 `bob`，可以直接執行。

## 先用 TCP 跑一次

在第一個終端機啟動礦工。

```sh
cargo run -- --transport tcp run-miner --blocks 5 --recipient bob
```

在第二個終端機啟動觀察節點。

```sh
cargo run -- --transport tcp follow --balance bob
```

礦工每挖出一個區塊，就會印出高度、`hash`、`prev_hash` 和 `nonce`。試著比對高度 2 的 `prev_hash` 和高度 1 的 `hash`，以及同一高度在兩個終端機上的 `hash`。每個挖出的雜湊都以 `000` 開頭。礦工每個區塊獲得 50 單位，其中 10 單位轉給 Bob，所以觀察節點在高度 5 會印出 `Balance bob: 50`。

礦工挖完後仍會提供完整快照，可以等到高度 5 再啟動觀察節點，看看它如何直接同步到最新高度。

## 換成 Zenoh 再跑一次

按 Ctrl+C 停止兩個節點。在兩條指令把 `--transport tcp` 改成 `--transport zenoh`，再依同樣順序啟動。

```sh
cargo run -- --transport zenoh run-miner --blocks 5 --recipient bob
```

```sh
cargo run -- --transport zenoh follow --balance bob
```

兩種方式都預設使用 `127.0.0.1:8080`。需要自訂位址時，礦工加上 `--listen IP:PORT`，觀察節點加上 `--connect IP:PORT`。TCP 觀察節點定期連線取快照。Zenoh 觀察節點連上礦工後訂閱快照，由礦工定期發布。兩個模式使用同一套鏈驗證規則，重新跑一輪時，每輪各自驗證自己的區塊與餘額。

## 程式碼導覽

- [挖出並串接區塊](src/blockchain.rs) 的 `mine_next_block` 將獎勵與示範轉帳放進區塊，並帶入前一個區塊的雜湊。
- [計算與驗證工作量證明](src/consensus.rs) 的 `find_proof_of_work` 逐個嘗試 nonce。收到區塊的節點只需使用區塊已有的 nonce 重算一次。
- [傳送與接收鏈快照](src/connection.rs) 的 `serve` 和 `follow` 根據 `--transport` 選擇通訊方式，再由共同的 `accept_snapshot` 驗證並更新本機鏈。

鏈資料預設保存在記憶體，可挖 1 到 100 個區塊，預設 20 個。本範例採單一礦工模型，區塊包含挖礦獎勵，也可包含示範轉帳或錢包發出的簽章交易。可用 `cargo run -- create-wallet alice` 建立本機錢包，再指定 `run-miner alice` 使用該錢包地址。錢包檔含未加密的私鑰，請使用示範用錢包。

執行 `cargo test --locked` 可驗證區塊與交易規則、兩種傳輸的同步與重連、簽章轉帳、存檔還原和鏈重組。更完整的資料流見 [mdBook](book/src/chapter_1.md)。各階段的驗收範圍見 [實作計畫](PLAN.md)。

## 在兩台主機上同步

在礦工所在的主機執行 `cargo run -- --transport tcp run-miner --listen 0.0.0.0:8080 --recipient bob`。在另一台主機執行 `cargo run -- --transport tcp follow --connect 礦工的IP:8080 --balance bob`，並將 `礦工的IP` 換成可連到該主機的 IP。要試 Zenoh 就在兩端一起換成 `--transport zenoh`。請在可信任的網路上執行示範，並讓兩端能透過指定的 TCP 埠通訊。

比對兩端同高度的雜湊，並確認 Bob 的餘額是該高度乘以 10。暫時中斷網路再恢復時，讓礦工與觀察節點繼續執行。觀察節點重新收到快照後，會追上礦工的高度。

## 送出一筆簽章交易

先在專案目錄執行 `cargo run -- create-wallet alice`。關閉前一輪的節點，再用 Alice 的錢包挖礦。這輪會挖 60 個區塊，方便在挖礦期間送出交易，並以 `bob` 當接收地址。

```sh
cargo run -- --transport tcp run-miner alice --blocks 60
```

在第二個終端機追蹤 Bob 的餘額。第一個區塊確認後，Bob 的餘額為 0。

```sh
cargo run -- --transport tcp follow --balance bob
```

在第三個終端機從 Alice 轉出 15 單位。最後的 `1` 是 Alice 的第一筆交易序號，下一筆使用 `2`。

```sh
cargo run -- --transport tcp send-transaction alice bob 15 1
```

CLI 收到「Transaction queued for the next block」時，礦工已驗證簽章、序號和可用餘額，交易在佇列裡。礦工把交易放入下一個區塊後，觀察節點在驗證成功的高度印出 `Balance bob: 15`。重跑時可把三條指令一起換成 `--transport zenoh`。

## 重啟後繼續挖礦

挖完第一個區塊後按 Ctrl+C，再執行完全相同的指令。

```sh
cargo run -- run-miner --blocks 1 --recipient bob --data-file chain.json
```

第二次會顯示 `Resumed height=1`，然後挖出高度 2。高度 2 的 `prev_hash` 會等於第一次印出的 `hash`。重新以 `cargo run -- follow --balance bob` 同步後，Bob 的餘額會是 20。請讓一個礦工使用一份資料檔。每輪的 `--blocks` 指本次新增的區塊數，整條鏈上限仍是 100 個挖出的區塊。

## 觀察分叉與鏈重組

在沒有 `branch-a.json` 和 `branch-b.json` 的目錄執行這組示範。先在第一個終端機挖一個區塊，然後在第二個終端機執行 `cargo run -- follow --balance bob`，看到 Bob 的餘額是 10。

```sh
cargo run -- run-miner --blocks 1 --recipient bob --data-file branch-a.json
```

停止第一個礦工，保持觀察節點運行。用另一個埠挖出第二條分支。這次把轉帳發給 Carol。等到高度 2 後停止這個礦工。

```sh
cargo run -- run-miner --listen 127.0.0.1:8081 --blocks 2 --recipient carol --data-file branch-b.json
```

在原本的埠啟動礦工，讓它採用較長的分支，再挖一個區塊。

```sh
cargo run -- run-miner --blocks 1 --recipient carol --data-file branch-a.json --adopt-chain branch-b.json
```

礦工會印出採用的高度、共同祖先高度和重新排隊的簽章交易數。觀察節點會印出 `Reorganized after height=0`，最後同步到高度 3，Bob 的餘額回到 0。兩條分支各自有效，但採用較長分支後，餘額會按該分支的交易重新計算。
