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

## 程式入口

從 `save` 看快照如何寫入暫存檔並替換舊檔，再從 `load_or_create` 看啟動時如何讀取並驗證快照。[storage.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/storage.rs)
