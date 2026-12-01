# 用 TCP 挖出第一條區塊鏈

用一個礦工和一個觀察節點，看看交易怎麼進入區塊、區塊怎麼接成鏈，以及其他節點如何重驗收到的資料。本章使用示範地址 `alice` 和 `bob`。所有指令都在專案目錄執行。礦工和觀察節點會持續運行，按 Ctrl+C 結束。

## 準備環境

使用 Rust stable 與 Cargo。在專案目錄先執行 `cargo build --locked`，下載相依套件並完成首次編譯，再開啟教學所需的終端機。

## 啟動礦工與觀察節點

在第一個終端機啟動礦工。

```sh
cargo run -- --transport tcp run-miner --blocks 5 --recipient bob
```

在第二個終端機啟動觀察節點。

```sh
cargo run -- --transport tcp follow --balance bob
```

礦工每挖出一個區塊，就會印出高度、`hash`、`prev_hash` 和 `nonce`。試著比對高度 2 的 `prev_hash` 和高度 1 的 `hash`，以及同一高度在兩個終端機上的 `hash`。每個挖出的雜湊都以 `000` 開頭。礦工每個區塊獲得 50 單位，其中 10 單位轉給 Bob，所以觀察節點在高度 5 會印出 `Balance bob: 50`。

礦工挖完後仍會提供完整快照，可以等到高度 5 再啟動觀察節點，看看它如何直接同步到最新高度。若省略 `--blocks`，礦工預設會挖 20 個區塊。

如果出現 `Address already in use`，先確認前一輪的礦工已用 Ctrl+C 停止。若埠仍被其他程式使用，這一輪可改用 `127.0.0.1:18080`。礦工指令加上 `--listen 127.0.0.1:18080`，觀察和送出交易的指令加上 `--connect 127.0.0.1:18080`。

## 從同一個創世區塊開始

兩個節點各自建立高度 0 的創世區塊。它的時間戳記、nonce 與交易內容都是固定的，所以產生相同的雜湊。之後每個區塊都在 `prev_hash` 記錄前一個區塊的雜湊。

## 礦工為區塊找出符合條件的 nonce

1. 礦工將 50 單位的獎勵放進區塊。有指定 `--recipient bob` 時，也記錄一筆礦工轉給 Bob 的 10 單位交易。
2. 礦工將時間戳記、前一個區塊的雜湊、nonce 和交易用 bincode 編碼，再計算 SHA-256。
3. 如果結果的十六進位字串開頭有三個零，礦工就儲存這個雜湊並把區塊接到鏈尾。否則增加 nonce，重新計算。

下一個區塊會引用剛挖出的雜湊。如果有人修改既有區塊的交易，原先存下來的雜湊會與重算結果不同。即使重挖這個區塊，後續區塊仍會引用原本的雜湊。

## 觀察節點如何接受快照

觀察節點先確認快照比本機鏈長，再從創世區塊依序檢查前一區塊的雜湊、時間戳記與交易規則。節點用每個區塊附帶的 nonce 重算雜湊，確認它符合工作量條件，也與區塊宣告的雜湊相符。全部通過後，節點才更新本機鏈並重算餘額。每筆轉入增加餘額，轉出減少餘額。

## 程式碼導讀

### 從指令走到挖礦迴圈

`main` 根據子指令決定角色。`run-miner` 建立礦工狀態，啟動通訊服務，再進入 `mine_blocks`。`follow` 則進入觀察節點的收取迴圈。礦工用 `tokio::select!` 等待兩類事件：計時器觸發就挖區塊，收到使用者交易就交給佇列。挖完指定數量後，計時器分支停用，網路仍取得最後一份快照。[main.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/main.rs)

### 區塊如何接到鏈尾

`Blockchain` 把區塊依高度放在 `Vec<Block>`。索引 0 是 `Block::genesis()`，所以鏈的高度是區塊數減一。`mine_next_block` 先用 `tip()` 讀取鏈尾，將它的雜湊寫入新區塊的 `prev_hash`，依序放入獎勵、選用的示範轉帳和待處理交易。以下兩行是把候選區塊變成鏈的一部分的地方。[blockchain.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/blockchain.rs)

```rust,ignore
consensus::find_proof_of_work(&mut block);
self.0.push(block);
```

`block_hash` 用固定的欄位順序編碼時間戳記、前一個雜湊、nonce 與交易。有簽章交易時，授權資料也會參與雜湊。`hash` 欄位存的是計算結果，重算時只使用上述輸入。`find_proof_of_work` 從 nonce 0 開始嘗試，雜湊符合 `000` 開頭時填入 `block.hash` 並返回。因此礦工需要反覆嘗試，驗證者只須拿區塊附帶的 nonce 計算一次。[consensus.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/consensus.rs)

### 觀察節點如何重驗收到的資料

`Blockchain::validate` 先檢查高度上限與創世區塊，再用 `windows(2)` 依次取得相鄰的區塊。對每組 `[前一塊, 目前這塊]`，`valid_successor` 檢查前一個雜湊是否吻合、時間有無倒退，以及 `verify_proof_of_work` 是否成功。最後用 `ledger()` 從頭重播交易，驗證獎勵、簽章與餘額。這些檢查都通過後，觀察節點才會接受候選鏈並印出 `Synced`。[blockchain.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/blockchain.rs) [connection.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/connection.rs)
