# 送出一筆簽章交易

這次用錢包簽署一筆轉帳，觀察它如何從等待入塊變成已確認的餘額。錢包 JSON 含未加密的私鑰，請使用示範用錢包。

## 建立或重用錢包並送出交易

先按 Ctrl+C 停止前一輪的兩個節點。執行 `cargo run -- list-wallet` 檢查本機錢包。若還沒有 Alice，執行 `cargo run -- create-wallet alice`。若已有同名錢包，直接沿用。`run-miner alice` 會讀取這個錢包的地址，因此接下來的挖礦獎勵是 Alice 可以簽名花用的資金。這輪會從創世區塊重新開始，會挖 60 個區塊，方便在挖礦期間送出交易。

```sh
cargo run -- --transport tcp run-miner alice --blocks 60
```

在第二個終端機追蹤 Bob 的餘額。第一個區塊確認後，Bob 的餘額為 0。

```sh
cargo run -- --transport tcp follow --balance bob
```

等第二個終端機印出 `Balance bob: 0`，表示已有區塊確認，Alice 已有挖礦獎勵可用。這時在第三個終端機從 Alice 轉出 15 單位。最後的 `1` 是 Alice 的第一筆交易序號，下一筆使用 `2`。

```sh
cargo run -- --transport tcp send-transaction alice bob 15 1
```

CLI 收到「Transaction queued for the next block」時，礦工已驗證簽章、序號和可用餘額，交易在佇列裡。礦工把交易放入下一個區塊後，觀察節點在驗證成功的高度印出 `Balance bob: 15`。若看到 `miner has finished mining`，停止礦工與觀察節點，再從本節第一條礦工指令開始。

若看到 `wallet alice.json not found`，確認終端機位於建立錢包時的目錄，再用 `cargo run -- list-wallet` 查已有的名稱。如果還沒建立，執行 `cargo run -- create-wallet alice`。若看到 `invalid wallet`，訊息會指出檔名和原因，可以改用另一個有效的示範錢包。

## 交易何時算確認

錢包用私鑰簽署發送地址、接收地址、金額與交易序號。礦工用公鑰確認簽章，並用公鑰推導發送地址。序號從 1 開始，每筆成功入塊的簽章交易增加一次。重送相同交易時，由於序號已使用，礦工會拒絕。

送出交易後，礦工會回覆是否接受排隊。礦工將先前排隊的交易納入可用餘額與序號的檢查，依到達順序把交易寫進下一個區塊。觀察節點重驗區塊內的交易後，才更新已確認的餘額。簽章交易的授權資料也參與區塊雜湊。

## 程式碼導讀

### 錢包怎麼產生一筆可驗證的交易

`AccountManager` 建立或載入錢包，私鑰用來簽署，公鑰可用來驗證簽章。`Account::generate_address` 由公鑰推導地址。`send-transaction` 呼叫 `Transaction::signed`，組合待簽的發送地址、接收地址、金額和序號，再用 `Account::sign_message` 簽署。送往礦工的 `Authorization` 有序號、公鑰和簽章。[account.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/account.rs) [transaction.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/transaction.rs)

### 排隊與入塊為什麼分開

1. `connection::submit` 把交易送到礦工。`enqueue` 將收到的交易交給礦工迴圈，再等待接受或拒絕的回覆。
2. `Blockchain::queue_transaction` 用 `ledger()` 從已確認的區塊重建帳本，再依序套用先前排隊的交易。新交易會以這份暫時計算的餘額與序號進行檢查，可以抓到兩筆排隊交易合計超支的情況。
3. `Ledger::apply_signed` 用公鑰比對發送地址並驗簽，確認序號是該發送者下一個可用序號，再檢查是否有足夠餘額。通過後才會扣款、入帳和記錄序號。排隊時這些變動只存在暫時帳本，所以 `follow` 上的已確認餘額還是 0。
4. 礦工挖下一塊時，用 `std::mem::take` 取出待處理交易並清空佇列，將取出的交易寫入區塊。`Ledger::apply_block` 先處理挖礦獎勵與選用的示範轉帳，再用同一個 `apply_signed` 驗證簽章交易。觀察節點接受這個區塊所在的快照後，才會看到 Bob 的餘額變成 15。

對照 `queue_transaction` 和 `validate`，可以看到礦工收件與觀察節點重驗都重用同一份帳本規則。[blockchain.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/blockchain.rs) [transaction.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/transaction.rs) [connection.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/connection.rs)
