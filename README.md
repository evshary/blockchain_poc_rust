# Rust 區塊鏈模擬

用 Rust 模擬區塊鏈。教學從挖礦和驗證區塊開始，接著示範簽章轉帳、重啟還原與分叉重組。主要章節用 TCP 同步，最後一章再換成 Zenoh。

**[開始教學](book/src/chapter_1.md)** · [完整章節目錄](book/src/SUMMARY.md)

## 建置與測試

需要 Rust stable 與 Cargo。在專案目錄執行：

```sh
cargo build --locked
cargo test --locked
```

測試涵蓋兩種傳輸的同步與重連、簽章轉帳、存檔還原和鏈重組。[實作計畫](PLAN.md)
