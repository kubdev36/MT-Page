# Tests

Các bài test của POC, tương ứng bảng test trong [docs/poc-scope.md](../docs/poc-scope.md). Mọi script dùng bản build release và công cụ `mtm-sim`.

```powershell
.\scripts\start-all.ps1           # build, migrate, chạy API + worker
.\tests\run-all.ps1               # chạy toàn bộ ở chế độ A, in bảng PASS/FAIL
.\tests\run-all.ps1 -Mode batch   # như trên, chế độ B
.\tests\failure\t02-kill-worker.ps1 -Count 5000   # chạy 1 bài, đổi tham số
```

| Thư mục | Bài | Kiểm chứng |
|---|---|---|
| `load/` | T01 `t01-unique-messages.ps1` | N tin khác nhau: lưu đủ, không trùng, WebSocket nhận đủ |
| `load/` | T07 `t07-duplicates-out-of-order.ps1` | Mỗi tin gửi 10 lần, đảo thứ tự: lưu 1 lần, tin mới nhất thắng |
| `failure/` | T02 `t02-kill-worker.ps1` | Kill worker giữa chừng: không mất tin. Ở chế độ B, worker chạy với `FLUSH_INTERVAL_MS=3000` để lúc kill chắc chắn có lô nằm trong RAM; bài in số job `Running` chưa commit và chỉ PASS khi số đó > 0 |
| `failure/` | T03 `t03-crash-after-commit.ps1` | Chết sau commit, trước ack: chạy lại không gây tác dụng phụ lần 2 |
| `failure/` | T04 `t04-postgres-down.ps1` | Tắt PG: trả 503, không có 200 giả, tự phục hồi |
| `failure/` | T11 `t11-websocket-resync.ps1` | Client headless (`mtm-sim listen --disconnect-after 60 --offline-secs 4`) ngắt WebSocket giữa chừng, kết nối lại rồi gọi REST resync. PASS khi REST bù được tin bị lỡ và client cuối cùng có đủ tập tin đã nhận 200 |
| `load/` | `bench-drain.ps1 [-Repeat 3]` | Thông lượng worker A và B (xả hàng đợi 5000 tin) |
| `load/` | `bench-modes.ps1 [-Rates 100,200] [-Repeat 3]` | Đầu-cuối A và B ở nhiều mức tốc độ |
| `load/` | `bench-normal.ps1` | Tải Normal 50 tin/s có client WebSocket, so với mục tiêu: webhook p95, UI p95, DB p95 |
| `load/` | `bench-resources.ps1 [-Rate 150] [-Repeat 3]` | RAM và CPU của `mtm-api`, `mtm-worker` lúc rảnh và lúc có tải, theo từng chế độ. CPU tính theo % một core |

Khi `-Repeat` lớn hơn 1, bảng tổng kết lấy trung vị (median) của các lần chạy. Kết quả đầy đủ lưu CSV ở `backend/runs/`.
| `integration/` | | Test Rust nằm cạnh crate: `cargo test --workspace -- --include-ignored` (cần Docker) |

Mỗi bài thoát với exit code 0 (PASS) hoặc 1 (FAIL). Log nằm ở `backend/logs/`, tập ID đã nhận 200 ở `backend/runs/<run>/accepted.txt`.
