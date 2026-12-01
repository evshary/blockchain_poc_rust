# 觀察分叉與鏈重組

本章用兩份快照建立兩條鏈，看看節點採用較長的有效分支後，先前確認的餘額如何改變。

## 建立兩條分支並切換

停止存檔示範的礦工與觀察節點。本節使用新的 `branch-a.json` 和 `branch-b.json`。若檔案已存在，可改用兩個新檔名，並在本節命令中一致替換。先在第一個終端機挖一個區塊，然後在第二個終端機執行 `cargo run -- follow --balance bob`，看到 Bob 的餘額是 10。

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

## 分叉時選擇哪一條鏈

兩個礦工可以引用同一個父區塊，卻放入不同交易，因而產生不同的雜湊。

```text
創世區塊 ─┬─ A1（轉給 Bob）
         └─ B1（轉給 Carol）─ B2（轉給 Carol）
```

這個示範每個區塊的挖礦難度相同，所以節點在有效分支中選擇較長的一條。同高度時保留本機鏈。若原本接受 A1 的節點收到 B2 所在的完整快照，會驗證 B1 與 B2，找到最後共同的創世區塊，再採用 B 分支。原本只存在 A1 的轉帳會從已確認餘額移除。

礦工啟動時可用 `--adopt-chain` 指定另一份快照。被捨棄分支上的簽章交易會按原本順序，依新鏈餘額、序號及佇列容量重新驗證。仍有效的交易回到佇列，等下一個區塊確認。分叉示範使用兩份檔案和一個對觀察節點提供快照的礦工。

## 程式入口

從 `adopt_longer_chain` 看節點如何驗證候選鏈、找到共同祖先，以及辨識哪些交易離開了已確認的鏈。[blockchain.rs](https://github.com/evshary/blockchain_poc_rust/blob/main/src/blockchain.rs)
