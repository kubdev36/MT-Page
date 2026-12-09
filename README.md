# MTMPage POC

POC kỹ thuật: tiếp nhận webhook đáng tin cậy, xử lý qua hàng đợi, ghi DB theo lô, hiển thị realtime.

Luồng: webhook → hàng đợi Apalis trong PostgreSQL → worker ghi theo lô (kèm outbox, cùng transaction) → Redis Pub/Sub → WebSocket → giao diện Next.js.

- Không mất tin: webhook chỉ trả 200 sau khi job đã commit vào PostgreSQL.
- Không trùng tin: chống trùng hai lớp, ở hàng đợi và bằng unique key `(channel, external_message_id)` của `messages`.
- Hiện tin sớm (chế độ C): tin hiện trên UI qua Redis trước khi ghi xong DB, rồi được thay bằng bản đã lưu.

## Yêu cầu

Docker Desktop, Rust stable (≥ 1.85, edition 2024), PowerShell hoặc bash.

## Chạy nhanh

```powershell
# 1. Docker (PG 55432, Redis 56379) + build release + migrate + chạy API và worker ở nền
.\scripts\start-all.ps1

# 2. Giao diện, mở http://localhost:3000
pnpm install
pnpm web

# 3. Bắn tin giả rồi kiểm tra (chạy trong backend/)
cd backend
.\target\release\mtm-sim.exe send --run demo --count 200 --rate 20 --conversations 10
.\target\release\mtm-sim.exe verify --run demo
```

| Script | Việc làm |
|---|---|
| `scripts\start-all.ps1 [-NoBuild]` | Bật Docker, build, migrate, chạy API và worker ở nền. Log ghi ở `backend\logs\` |
| `scripts\stop-all.ps1` | Tắt API và worker |
| `scripts\reset-db.ps1 -Yes` | Xóa toàn bộ dữ liệu test, giữ nguyên schema |
| `tests\run-all.ps1 [-Mode batch]` | Chạy T01, T07, T02, T03, T04, T11, T15, T16, T17 ở chế độ C (mặc định, chạy thêm T12, T13, T14) hoặc B. Xem [tests/README.md](tests/README.md) |
| `tests\load\bench-stages.ps1` | Đo độ trễ từng chặng và tải PG theo chế độ B và C. Kết quả CSV ở `backend\runs\`. Các script đo khác xem [tests/README.md](tests/README.md) |

Muốn xem log trực tiếp thì không dùng `start-all`, mà chạy từng tiến trình trong terminal riêng: `.\target\release\mtm-api.exe serve` và `.\target\release\mtm-worker.exe`. Số đo độ trễ phải lấy từ bản `--release`; bản debug chậm hơn khoảng 30 lần.

## API

| Endpoint | Mô tả |
|---|---|
| `POST /webhooks/mock` | Nhận tin giả. 200 = đã vào hàng đợi bền (`duplicate: true` nếu trùng); 400 sai dữ liệu; 403 kênh ngoài phạm vi; 503 PG lỗi, gửi lại |
| `GET /conversations?channels=` | Danh sách hội thoại, mới nhất trước |
| `GET /conversations/{id}/messages?before=&limit=` | Lịch sử tin, phân trang bằng cursor |
| `POST /conversations/{id}/read` | Đánh dấu đã đọc |
| `GET /ws?channels=` | WebSocket: `hello`, `message.persisted`, `resync` |

## Công cụ mtm-sim

| Lệnh | Mô tả |
|---|---|
| `send --run X --count N --rate R [--conversations C] [--dup-each K] [--shuffle] [--demo]` | Gửi webhook; ghi ID nhận 200 vào `runs/X/accepted.txt`. `--demo`: nội dung tin mẫu dễ đọc |
| `listen --run X [--seconds S] [--expect N] [--disconnect-after N]` | Client WebSocket giống UI: upsert theo key, pending không bao giờ đè persisted, resync qua REST. Ghi `runs/X/ws.csv` |
| `verify --run X` | Chờ hàng đợi rỗng, so tập ID với DB, kiểm tra outbox, unread, tin cuối, DLQ. Độ trễ lưu tính đến lúc COMMIT thật |
| `stages --run X` | Tách độ trễ theo chặng: enqueue → chờ hàng đợi → chờ gom lô → ghi DB → outbox → WebSocket |

Log mặc định là JSON, mỗi dòng một sự kiện. Muốn log dễ đọc khi dev thì đặt `$env:LOG_FORMAT="pretty"`. Mức log đặt qua `RUST_LOG`, ví dụ `RUST_LOG=debug`.

## Test

```powershell
cd backend
cargo test --workspace                       # unit test, không cần Docker
cargo test --workspace -- --include-ignored  # thêm integration test, cần docker compose up
```

## Cấu hình

Đọc từ biến môi trường hoặc file `.env`. Mẫu ở [.env.example](.env.example), giá trị mặc định ở [config.rs](backend/crates/common/src/config.rs).

| Biến | Mặc định | Ý nghĩa |
|---|---|---|
| `DATABASE_URL` | `postgres://poc:poc@127.0.0.1:55432/mtmpage` | |
| `REDIS_URL` | `redis://127.0.0.1:56379` | |
| `API_BIND` | `127.0.0.1:3001` | |
| `PROCESSING_MODE` | `write-behind` | `write-behind` (C, mặc định: gom lô ghi DB + hiện tin sớm qua Redis pending, ADR-004) / `batch` (B: chỉ gom lô, tin hiện sau khi commit). Chế độ A (`baseline`) đã bỏ (ADR-007). Đặt cho **cả API và worker** |
| `MOCK_CHANNELS` | `oa-test-001,oa-test-002,oa-test-003` | Các kênh API chấp nhận (phạm vi) |
| `FAULT_SLEEP_AFTER_COMMIT_MS` | (trống) | **Chỉ để test T03**: worker ngủ sau commit, trước ack |
| `PG_ACQUIRE_TIMEOUT_MS` | `1000` | Thời gian chờ lấy kết nối PG. Ngắn để PG chết thì trả 503 nhanh |
| `QUEUE_HEARTBEAT_SECS` × `QUEUE_MISSED_HEARTBEATS` | 2 × 5 | = 10 s, sau thời gian này job của worker chết được thu hồi |
| `QUEUE_MAX_ATTEMPTS` | `10` | Số lần thử tối đa. Crash cũng bị tính |
| `QUEUE_WAKEUP` | `redis` | Cách báo worker có job mới. `redis`: API `PUBLISH` sau khi enqueue, trigger NOTIFY của Apalis bị tắt (bỏ khóa toàn cục lúc commit, xem ADR-005). `notify`: trigger của Apalis như cũ. Đặt cho **cả API và worker**; API tự bật/tắt trigger khi khởi động |
| `JOBS_RETENTION_SECS` | `604800` (7 ngày) | Worker xóa job **Done** cũ hơn mức này (Apalis không tự xóa). Không đụng job Pending/Running/Failed. Phải dài hơn thời gian các kênh có thể gửi lại webhook |
| `JOBS_CLEANUP_INTERVAL_SECS` | `3600` | Chu kỳ dọn; `0` = tắt |
| `JOBS_CLEANUP_BATCH` | `5000` | Số dòng mỗi lần xóa (transaction ngắn) |
| `OUTBOX_RETENTION_SECS` | `604800` (7 ngày) | Cùng lượt dọn, worker xóa event outbox **đã publish** cũ hơn mức này (ADR-008). Event chưa publish không bao giờ bị xóa. `0` = giữ mãi |
| `QUEUE_POLL_MS` | `200` | Worker vẫn lấy job ít nhất mỗi khoảng này khi không được đánh thức (mất tín hiệu, Redis chết) |
| `WORKER_CONCURRENCY` | `200` | Số job xử lý đồng thời trong 1 worker |
| `BATCH_SIZE` / `FLUSH_INTERVAL_MS` / `BATCH_MAX_BYTES` | 100 / 200 / 1 MiB | Chế độ B và C: một lô được ghi khi đạt giới hạn nào trước. `FLUSH_INTERVAL_MS=0` = flush thích ứng (ghi ngay khi không còn tin chờ) |

## Cấu trúc

```text
POC-MTPAGE/
├── apps/web/                   # Next.js 16 + TanStack Query + Tailwind 4
│   └── src/
│       ├── app/                # route, layout, providers
│       ├── components/inbox/   # TopNav, SideBar, ConversationList, ChatPanel, CustomerPanel
│       └── lib/                # api (REST + kiểu dữ liệu), realtime (WS), queries, format, utils
├── backend/
│   ├── Cargo.toml              # Cargo workspace, pin phiên bản dùng chung
│   ├── migrations/             # Schema nghiệp vụ (sqlx migrate)
│   ├── crates/
│   │   ├── api/                # binary mtm-api: webhook, REST, WebSocket, health
│   │   ├── worker/             # binary mtm-worker: handler ingest, outbox dispatcher, supervisor
│   │   ├── domain/             # quy tắc nghiệp vụ không IO (validate tin đến)
│   │   ├── contracts/          # DTO, envelope, event (không IO)
│   │   ├── database/           # pool PG, ghi tin, đọc hội thoại, outbox
│   │   ├── queue/              # apalis-postgres + các quy tắc ADR-001
│   │   ├── realtime/           # Redis Pub/Sub: publisher (worker), subscriber và hub (api)
│   │   └── common/             # config, logging
│   └── tools/sim/              # binary mtm-sim: bắn tải, nghe WS, verify
├── tests/
│   ├── load/                   # T01, T07, các script đo hiệu năng
│   └── failure/                # T02, T03, T04, T11, T12-T14 (chế độ C), T15-T17
├── scripts/                    # start-all, stop-all, reset-db
├── spikes/apalis-pg/           # spike M0, giữ lại làm bằng chứng
├── docker-compose.yml
├── pnpm-workspace.yaml
└── README.md
```
