# R Auto Shutdown 架構

| 問題 | 讀碼入口 |
| --- | --- |
| 為什麼啟動主畫面或每週提醒？ | [main.rs](../../src/main.rs) 的 `main` 分派 CLI 參數與一般 GUI。 |
| 延後、取消與到期如何互動？ | [lib.rs](../../src/lib.rs) 的 `Timer` 集中管理單次倒數、剩餘時間與模式。 |
| 提醒是否置頂、什麼時機再次顯示？ | [notification.rs](../../src/notification.rs) 負責 egui 提醒視窗與使用者操作。 |
| Windows 每週規則怎麼持久化？ | [schedule.rs](../../src/schedule.rs) 負責保存與註冊排程、辨認本次提醒。 |

## 單次倒數

[ShutdownApp](../../src/app.rs) 收集輸入並管理 timer。每次更新會用 `Timer::poll` 檢查時間，傳入 [shutdown::execute](../../src/shutdown.rs) 作為到期執行的 callback。測試以替身 callback 區分模擬、取消與真正到期，修改計時邏輯後可直接從 [lib.rs 的測試](../../src/lib.rs) 驗證。

## 每週提醒

1. [main.rs](../../src/main.rs) 辨認排程啟動模式，將參數交給 `schedule::prepare_reminder`。
2. 取得有效 session 才會進入 `notification::run_weekly`。本次觸發是否已被處理由排程層判斷，畫面層接手顯示、取消及延後。
3. 使用 `--dry-run` 進行桌面驗證。跨午夜、最小化、取消與延後的操作檢查見 [待辦](../../TODO.md)；CI 各平台編譯與檢查項目見 [Rust CI](../../.github/workflows/ci.yml)。
