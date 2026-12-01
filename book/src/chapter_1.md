# 用 TCP 挖出第一條區塊鏈

礦工負責產生新區塊，觀察節點負責下載和驗證整條鏈。本章用兩個終端機扮演這兩個角色，看看第二個區塊怎麼接上第一個，以及兩端如何確認自己看到的是同一條鏈。本章使用示範地址 `alice` 和 `bob`。所有指令都在專案目錄執行。礦工和觀察節點會持續運行，按 Ctrl+C 結束。

## 準備環境

使用 Rust stable 與 Cargo。在專案目錄先執行 `cargo build --locked`，下載相依套件並完成首次編譯，再開啟教學所需的終端機。

## 啟動礦工與觀察節點

在第一個終端機啟動礦工。

```sh
cargo run -- --transport tcp run-miner --blocks 5 --recipient bob
```

等第一個終端機出現 `TCP listening on 127.0.0.1:8080`，再在第二個終端機啟動觀察節點。

```sh
cargo run -- --transport tcp follow --balance bob
```

在兩個終端機找這三個結果：

1. 礦工印出 `Mined height=2` 時，將該行的 `prev_hash` 與 `Mined height=1` 的 `hash` 比對。這兩個值相同，表示區塊 2 引用了區塊 1。
2. 觀察節點印出 `Synced height=5` 時，比對兩個終端機上高度 5 的 `hash`，兩個值應相同。
3. 觀察節點印出 `Balance bob: 50`。每個區塊的 50 單位挖礦獎勵中，有 10 單位轉給 Bob，五個區塊合計 50。

`hash` 是依區塊內容算出的雜湊值。`nonce` 是礦工每次嘗試時改變的數字。在本例中，有效的挖礦雜湊會以 `000` 開頭。

快照是某一時刻的完整鏈資料。礦工挖完後仍會提供最後一份快照，因此即使觀察節點啟動較晚，也能直接看到高度 5。若省略 `--blocks`，礦工預設會挖 20 個區塊。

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

第一次讀程式時，可以先找 `mine_next_block`，再回來看主程式怎麼呼叫它。

`main` 解析 CLI 參數並交給 `run`，由 `run` 根據子指令決定角色。收到 `run-miner` 時，`run_miner` 會建立礦工狀態，啟動通訊服務，再進入 `mine_blocks`。`follow` 則進入觀察節點的收取迴圈。礦工用 `tokio::select!` 等待兩類事件：計時器觸發就挖區塊，收到使用者交易就交給佇列。挖完指定數量後，計時器分支停用，網路仍取得最後一份快照。[main.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/main.rs)

### 區塊如何接到鏈尾

`Blockchain` 把區塊依高度放在 `blocks` 欄位，型別是 `Vec<Block>`。索引 0 是 `Block::genesis()`，所以鏈的高度是區塊數減一。`mine_next_block` 先用 `tip()` 讀取鏈尾，將它的雜湊寫入新區塊的 `prev_hash`，依序放入獎勵、選用的示範轉帳和待處理交易。以下兩行是把候選區塊變成鏈的一部分的地方。[blockchain.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/blockchain.rs)

```rust,ignore
consensus::find_proof_of_work(&mut block);
self.blocks.push(block);
```

`block_hash` 用固定的欄位順序編碼時間戳記、前一個雜湊、nonce 與交易。有簽章交易時，授權資料也會參與雜湊。`hash` 欄位存的是計算結果，重算時只使用上述輸入。`find_proof_of_work` 從 nonce 0 開始嘗試，雜湊符合 `000` 開頭時填入 `block.hash` 並返回。因此礦工需要反覆嘗試，驗證者只須拿區塊附帶的 nonce 計算一次。[consensus.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/consensus.rs)

### 觀察節點如何重驗收到的資料

`Blockchain::validate` 先檢查高度上限與創世區塊，再用 `windows(2)` 依次取得相鄰的區塊。對每組 `[前一塊, 目前這塊]`，`valid_successor` 檢查前一個雜湊是否吻合、時間有無倒退，以及 `verify_proof_of_work` 是否成功。最後用 `ledger()` 從頭重播交易，驗證獎勵、簽章與餘額。這些檢查都通過後，觀察節點才會接受候選鏈並印出 `Synced`。[blockchain.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/blockchain.rs) [connection.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/connection.rs)
