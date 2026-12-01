# Rust 區塊鏈模擬

用 Rust 模擬工作量證明、區塊與交易驗證，以及節點如何透過 TCP socket 或 Zenoh 同步。教學從單一礦工和一個觀察節點開始，逐步帶到簽章轉帳、重啟還原和分叉重組。

**[開始教學](book/src/chapter_1.md)** · [完整章節目錄](book/src/SUMMARY.md)

## 建置與測試

需要 Rust stable 與 Cargo。在專案目錄執行：

```sh
cargo build --locked
cargo test --locked
```

測試涵蓋兩種傳輸的同步與重連、簽章轉帳、存檔還原和鏈重組。[實作計畫](PLAN.md)
