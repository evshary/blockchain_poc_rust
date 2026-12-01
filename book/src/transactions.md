# 送出一筆簽章交易

這次用錢包簽署一筆轉帳，觀察它如何從等待入塊變成已確認的餘額。錢包 JSON 含未加密的私鑰，請使用示範用錢包。

## 建立或重用錢包並送出交易

先按 Ctrl+C 停止前一輪的兩個節點。執行 `cargo run -- list-wallet` 檢查本機錢包。若還沒有 Alice，執行 `cargo run -- create-wallet alice`。若已有同名錢包，直接沿用。這輪會挖 60 個區塊，方便在挖礦期間送出交易，並以 `bob` 當接收地址。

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

CLI 收到「Transaction queued for the next block」時，礦工已驗證簽章、序號和可用餘額，交易在佇列裡。礦工把交易放入下一個區塊後，觀察節點在驗證成功的高度印出 `Balance bob: 15`。若看到 `miner has finished mining`，停止礦工與觀察節點，再從本節第一條礦工指令開始。切換通訊時，將三條指令一起換成 `--transport zenoh`，沿用 Alice 的錢包。

## 交易何時算確認

錢包用私鑰簽署發送地址、接收地址、金額與交易序號。礦工用公鑰確認簽章，並用公鑰推導發送地址。序號從 1 開始，每筆成功入塊的簽章交易增加一次。重送相同交易時，由於序號已使用，礦工會拒絕。

TCP 用交易請求位元組和長度前綴送出交易 JSON。Zenoh 對 `blockchain-poc/v1/transaction` 發送查詢，並把交易放入查詢的 payload。兩種方式都會收到礦工回覆。礦工將先前排隊的交易納入可用餘額與序號的檢查，依到達順序把交易寫進下一個區塊。觀察節點重驗區塊內的交易後，才更新已確認的餘額。簽章交易的授權資料也參與區塊雜湊。

## 程式入口

從 `Ledger::apply_signed` 看簽章、序號與餘額的驗證規則。[transaction.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/transaction.rs)
