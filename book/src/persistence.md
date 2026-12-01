# 存檔並在重啟後繼續挖礦

鏈資料預設保存在記憶體。這次用一份 JSON 檔跨兩次啟動保留區塊。

## 沿用同一個鏈存檔

停止前一輪的礦工與觀察節點。首次示範請用一個尚未存在的 `chain.json`，或為這次示範選新的檔名。挖完第一個區塊後按 Ctrl+C，再以同一個檔名重跑指令。

```sh
cargo run -- run-miner --blocks 1 --recipient bob --data-file chain.json
```

第二次會顯示 `Resumed height=1`，然後挖出高度 2。高度 2 的 `prev_hash` 會等於第一次印出的 `hash`。重新以 `cargo run -- follow --balance bob` 同步後，Bob 的餘額會是 20。請讓一個礦工使用一份資料檔。每輪的 `--blocks` 指本次新增的區塊數，整條鏈上限仍是 100 個挖出的區塊。

## 重啟時如何還原狀態

指定 `--data-file` 後，礦工每挖出一個區塊，就把完整 JSON 鏈寫入暫存檔，再以該檔替換舊快照。重新啟動時，礦工像觀察節點一樣驗證已存的鏈，然後用鏈上的交易重建餘額。等待入塊的交易只在記憶體佇列中，重啟後可用原序號重新送出尚未確認的交易。

## 程式碼導讀

### 啟動時決定從哪個區塊開始

`run_miner` 看到 `--data-file` 便呼叫 `storage::load_or_create`。指定的檔案還沒建立時，從 `Blockchain::new()` 開始。已存在的檔案要通過 `decode_chain` 的 JSON 解析與區塊鏈驗證，才會交給礦工繼續使用。檔案毀損時，指令回報錯誤，原檔會留在磁碟上。[main.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/main.rs) [storage.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/storage.rs)

### 同一份快照怎麼寫入磁碟與送上網路

`mine_blocks` 每次只把鏈序列化一次。下面三行依序產生 JSON、在指定資料檔時保存快照，最後更新通訊端可讀取的最新快照。保存失敗時，第二行的 `?` 會回報錯誤，第三行便不會執行。[main.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/main.rs)

```rust,ignore
let snapshot = serde_json::to_vec(&mining.chain)?;
mining.save(&snapshot)?;
snapshots.send_replace(snapshot);
```

`storage::save` 把資料完整寫進同目錄的暫存檔，再替換原檔。重啟時只需要讀回區塊，程式會重播區塊裡的交易來算餘額。等待中的交易仍只存在 `MiningState.pending`，所以重啟後需要重送仍未確認的交易。[storage.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/storage.rs) [blockchain.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/blockchain.rs)
