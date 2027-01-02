# Tests

## Đợt kiểm tra độ tin cậy 25/12/2026

Chạy trên stack riêng (cổng 3101, PostgreSQL 55433, Redis 56380):

```powershell
.\scripts\test-stack.ps1 start
.\scripts\test-stack.ps1 integration
.\scripts\test-stack.ps1 e2e
.\scripts\test-stack.ps1 run all
.\scripts\test-stack.ps1 bench -Rate 50 -Duration 5m -Agents 100 -Ws 20
```

Integration dùng database `mtmpage_review_test`, Redis test DB 15; bài S3 dùng bucket test riêng `mtm-test` của MinIO local (cần `docker compose up -d s3 s3-bucket`). Không chạy integration hay browser tests đồng thời với bộ sự cố vì bộ sự cố tắt PostgreSQL/Redis/API. Chờ build kết thúc trước khi đo tải.

T38 bổ sung tin shop giống nội dung nhưng khác mã: giữ để đối soát, lưu một lần theo quyết định vận hành; sự kiện chờ quá 20 giây được giữ qua lần khởi động lại worker. T41 kiểm tra truy vấn số liệu vận hành, phát hiện API dừng và hết cảnh báo khi phục hồi. Xem `deploy/OPERATIONS.md`.

Bài k6 nay gồm tìm kiếm mỗi 5 lượt và báo cáo nhân viên mỗi 20 lượt, bên cạnh nhận tin, đọc, gửi và WebSocket. Ngưỡng p95 lần lượt 500 ms và 1000 ms; tài khoản chạy tải cần quyền báo cáo (tester của helper là director). Kết quả chỉ áp dụng cho cấu hình và dữ liệu lúc chạy, không tự suy ra sức tải production.

Các bài test của POC. Mọi script dùng bản build release và công cụ `mtm-sim`.

```powershell
.\scripts\start-all.ps1           # build, migrate, chạy API + worker + nền tảng giả
.\tests\run-all.ps1               # chạy toàn bộ T01–T44, in bảng PASS/FAIL
.\tests\run-all.ps1 -Only core   # chỉ bộ chính (khoảng 8 phút), như CI chạy ở mỗi lần push
# Chỉ còn một chế độ xử lý: write-behind (ADR-010)
.\tests\failure\t02-kill-worker.ps1 -Count 5000   # chạy 1 bài, đổi tham số
```

| Thư mục | Bài | Kiểm chứng |
|---|---|---|
| `load/` | T01 `t01-unique-messages.ps1` | N tin khác nhau: lưu đủ, không trùng, WebSocket nhận đủ |
| `load/` | T07 `t07-duplicates-out-of-order.ps1` | Mỗi tin gửi 10 lần, đảo thứ tự: lưu 1 lần, tin mới nhất thắng |
| `failure/` | T02 `t02-kill-worker.ps1` | Kill worker giữa chừng: không mất tin. Worker chạy với `FLUSH_INTERVAL_MS=3000` để lúc kill chắc chắn có lô nằm trong RAM; bài in số job `Running` chưa commit và chỉ PASS khi số đó > 0 |
| `failure/` | T03 `t03-crash-after-commit.ps1` | Chết sau commit, trước ack: chạy lại không gây tác dụng phụ lần 2 |
| `failure/` | T04 `t04-postgres-down.ps1` | Tắt PG: trả 503, không có 200 giả, tự phục hồi |
| `failure/` | T11 `t11-websocket-resync.ps1` | Client headless (`mtm-sim listen --disconnect-after 60 --offline-secs 4`) ngắt WebSocket giữa chừng, kết nối lại rồi gọi REST resync. PASS khi REST bù được tin bị lỡ và client cuối cùng có đủ tập tin đã nhận 200 |
| `failure/` | T12 `t12-read-merge-pending.ps1` | Tắt worker rồi gửi tin: REST (F5) vẫn thấy đủ tin ở trạng thái pending, hội thoại mới mang id tạm (âm). Bật worker: mọi tin persisted, Redis không còn pending của run |
| `failure/` | T13 `t13-redis-subscriber-drop.ps1` | Ngắt subscription Redis của API (`CLIENT KILL TYPE pubsub`) giữa lúc có tải: client nhận `resync`, tải lại qua REST, đủ tin |
| `failure/` | T14 `t14-redis-down.ps1` | Tắt Redis vài giây giữa lúc có tải: webhook vẫn trả 200 (0 lỗi), tin hiện sau khi commit DB (fallback), không mất tin |
| `failure/` | T15 `t15-jobs-cleanup.ps1` | Tác vụ dọn `apalis.jobs` chỉ xóa job Done đủ cũ, xóa theo nhiều lô nhỏ, giữ nguyên job Failed (DLQ) và Pending, không đụng `messages`. Gửi lại đúng các tin cũ sau khi dọn: được nhận như job mới nhưng không sinh tin trùng |
| `failure/` | T16 `t16-multi-worker.ps1` | 3 worker cùng chạy, 3000 tin gửi 2 lần, xáo trộn, dồn vào 5 hội thoại (tranh chấp tối đa). Kill worker 2 giữa chừng và không bật lại; hai worker còn lại phải xử lý nốt job của nó. Không mất, không trùng, unread và tin cuối đúng; báo cáo số retry và deadlock |
| `failure/` | T17 `t17-outbox-cleanup.ps1` | Tác vụ dọn outbox chỉ xóa event đã publish đủ cũ, theo nhiều lô nhỏ, giữ event chưa publish và event còn trong hạn, không đụng `messages`. Xóa cả job lẫn event rồi gửi lại đúng các tin cũ (trường hợp xấu nhất): worker xử lý lại nhưng không sinh tin trùng, không sinh lại event. Một run mới sau khi dọn vẫn lưu và publish bình thường |
| `failure/` | T18 `t18-replies-flaky-platform.ps1` | Trả lời qua nền tảng chập chờn: 20 % yêu cầu lỗi 503, 10 % phản hồi bị mất (nền tảng đã nhận nhưng trả 503). Mỗi tin trả lời gửi 2 lần cùng lúc với cùng mã (bấm 2 lần). Mỗi tin lưu 1 lần, gửi hết, mỗi khách nhận đúng 1 lần, đúng thứ tự từng hội thoại |
| `failure/` | T19 `t19-replies-crash-after-send.ps1` | Kill worker sau khi nền tảng đã nhận tin nhưng trước khi ghi "đã gửi" (`FAULT_SLEEP_AFTER_SEND_MS`). Sau 30 s worker mới gửi lại với cùng `Idempotency-Key`: không mất, khách không nhận trùng |
| `failure/` | T20 `t20-replies-platform-down.ps1` | Nền tảng sập: tin nằm "đang gửi", không mất; lên lại thì gửi hết theo thứ tự; tin `#reject` (400) lỗi ngay. Hết lượt thử (`OUTBOUND_MAX_ATTEMPTS=2`) thì "Gửi lỗi"; bấm "Thử lại" (2 lần) thì gửi đúng 1 bản |
| `failure/` | T21 `t21-worker-watchdog.ps1` | Worker treo mà không báo lỗi (khóa dòng heartbeat của nó trong `apalis.workers`): watchdog bỏ instance sau orphan timeout (10 s) và dựng instance mới; gửi tin trong lúc treo vẫn đủ, không trùng, webhook 0 lỗi |
| `failure/` | T22 `t22-images.ps1` | Ảnh hai chiều. Nền tảng sập: tin có ảnh vẫn lưu ngay, ảnh chờ; lên lại với 30 % lỗi thì tải đủ, đúng từng byte. Ảnh không tải được (404, không phải ảnh, host không cho phép): tin vẫn còn, `GET /media` trả 410. Trả lời bằng ảnh qua nền tảng chập chờn, mỗi tin gửi 2 lần: khách nhận đúng 1 bản, đúng thứ tự, đúng từng byte. File không hợp lệ bị từ chối (415, 413, 400). Sticker của khách: nền tảng sập thì tin vẫn lưu ngay, lên lại thì tải đủ, đúng từng byte. Sticker của nhân viên qua nền tảng chập chờn, mỗi tin gửi 2 lần: khách nhận đúng 1 bản, đúng thứ tự |
| `failure/` | T23 `t23-replies-zalo.ps1` | Trả lời qua API kiểu Zalo, nơi gửi hai lần là khách nhận hai tin. (A) 10 % phản hồi bị mất, 5 % lỗi, nhiều tin hơn giới hạn 100 lượt/phút của OA; (B) kill worker sau khi Zalo nhận tin, trước khi ghi "đã gửi": không tin nào bị gửi trùng, đúng thứ tự; tin Zalo báo lỗi -200 để nhân viên gửi lại. (C) Mất phản hồi mà lịch sử không có tin: thành "chưa rõ đã gửi", hệ thống không tự gửi lại, nhân viên chọn gửi lại hoặc đánh dấu đã gửi. (D) 1 tin có chữ và 3 ảnh thành 3 tin đúng thứ tự; ảnh trên 1 MB bị từ chối ngay. (E) Sticker bị mất phản hồi: tìm thấy trong lịch sử, khách nhận đúng 1 lần. Khoảng 4 phút |
| `failure/` | T24 `t24-files.ps1` | File hai chiều. Nền tảng sập: tin có file vẫn lưu ngay; lên lại với 30 % lỗi thì tải đủ, đúng từng byte, chỉ cho tải về với tên đã làm sạch. File không tải được (404, trên 50 MB, host không cho phép): tin vẫn còn, `GET /media` trả 410. Trả lời bằng file qua nền tảng chập chờn, mỗi tin gửi 2 lần: khách nhận đúng 1 bản, đúng tên. File sai loại, chương trình đổi đuôi thành .pdf, file quá 5 MB bị từ chối. Qua API kiểu Zalo với 40 % phản hồi bị mất: mỗi trả lời thành tin chữ rồi tin file, không trùng |
| `failure/` | T25 `t25-location.ps1` | Khách gửi vị trí, mỗi tin gửi 2 lần: lưu 1 lần, đúng tọa độ, danh sách hội thoại ghi `[Vị trí]`, không tạo việc tải file. Tắt worker thì tin pending vẫn có tọa độ. Tọa độ ngoài phạm vi hoặc thiếu bị từ chối (400) |
| `failure/` | T26 `t26-link.ps1` | Khách gửi liên kết, mỗi tin gửi 2 lần: lưu 1 lần, đủ địa chỉ và mô tả, danh sách hội thoại ghi `[Liên kết] ...`, ảnh nhỏ được tải về. Tắt worker thì tin pending vẫn có liên kết. Ảnh hỏng hoặc mô tả quá dài không làm mất tin. Địa chỉ không phải http(s) bị từ chối (400) |
| `failure/` | T27 `t27-video.ps1` | Khách gửi video, mỗi tin gửi 2 lần, nền tảng sập rồi trả 30 % lỗi: lưu 1 lần, video và ảnh bìa tải về đúng từng byte. Đọc từng phần (`Range`) để tua. Video quá 50 MB, không còn hoặc không phải video: tin vẫn giữ |
| `failure/` | T28 `t28-voice.ps1` | Khách gửi tin thoại (AMR), mỗi tin gửi 2 lần, nền tảng sập rồi trả 30 % lỗi: lưu 1 lần, đổi sang MP3 đúng thời lượng, đọc từng phần được. File hỏng hoặc worker không có ffmpeg: giữ nguyên file gốc. Cần `ffmpeg` và `ffprobe` |
| `failure/` | T29 `t29-quote.ps1` | Trả lời trích dẫn, cả hai chiều. Nhân viên trích dẫn tin của khách khi nền tảng lỗi 30 % và mất 20 % phản hồi: gửi đúng 1 lần, đúng mã tin được trích. Khách trích dẫn tin của nhân viên: hiện đúng từ lúc tin còn pending. Tin gốc về sau vẫn tìm ra; không có tin gốc thì tin vẫn giữ. Qua API kiểu Zalo: mất phản hồi vẫn gửi đúng 1 lần |
| `failure/` | T30 `t30-receipts.ps1` | Khách đã nhận, đã xem tin trả lời, mỗi sự kiện báo 2 lần: hiện đúng, mỗi thay đổi chỉ một event. Sự kiện tới trước khi worker kịp ghi mã tin: không mất. 40 tin cùng lúc, nền tảng tự báo: tất cả thành đã xem |
| `failure/` | T31 `t31-unsupported.ps1` | Khách gửi loại tin chưa biết, mỗi tin gửi 2 lần: vẫn lưu 1 lần, hiện "[Tin chưa hỗ trợ]", giữ nguyên dữ liệu gốc, chữ đi kèm không mất. GIF hiện như ảnh. Loại đã biết mà sai dữ liệu vẫn bị từ chối |
| `failure/` | T32 `t32-labels.ps1` | 5 yêu cầu gắn cùng một nhãn cùng lúc: chỉ gắn 1 lần, 1 dòng lịch sử, 1 sự kiện. Tắt nhãn thì hội thoại cũ vẫn giữ; xóa nhãn thì mất. Lọc theo nhãn và "chưa gắn nhãn". Phím tắt trùng, dữ liệu sai bị từ chối |
| `failure/` | T37 `t37-connected-page.ps1` | Page kết nối bằng `mtm-api page connect` (ADR-030), worker không có `ZALO_ACCESS_TOKENS`. (A) Token lưu trong DB đã mã hóa, không có bản rõ; mọi trả lời đi qua API kiểu Zalo. (B) Zalo không nhận token (-216): tin "Gửi lỗi" ngay ở lần thử đầu kèm lý do, page thành `token_invalid`. (C) Kết nối lại: page `active`, nhân viên gửi lại tin đó, khách nhận đúng 1 lần. (D) Ngắt kết nối: token bị xóa, hộp thư không nhận trả lời cho page nữa. Cuối bài page trở lại như cũ |
| `failure/` | T38 `t38-zalo-webhook.ps1` | Webhook Zalo (ADR-030), sự kiện do API kiểu Zalo của `mtm-sim` gửi, có chữ ký. (A) Chữ, ảnh, sticker, tin trả lời một tin khác, mỗi sự kiện Zalo gửi 2 lần: mỗi tin lưu 1 lần, tiếng Việt đúng, ảnh và sticker được lưu. (B) Sai chữ ký: 401, không lưu gì. (C) Trả lời từ MTMPage: tin Zalo gửi về không hiện lần hai. (D) Nhân viên gõ ở trang OA của Zalo: hiện 1 lần, không có người gửi, là tin cuối. (E) Đã xem. (F) Tên khách lấy từ Zalo; page ghi lúc nhận sự kiện. (G) OA chưa kết nối: trả lời rồi bỏ. Cuối bài page và API trở lại như cũ |
| `failure/` | T39 `t39-token-renewal.ps1` | Gia hạn token Zalo của page kết nối (ADR-030), refresh token của bộ giả lập chỉ dùng được 1 lần như của Zalo. (A) Kết nối kèm refresh token: gia hạn ngay, biết lúc hết hạn (khoảng 25 giờ), mọi trả lời đi bằng token mới. (B) Zalo báo token hết hạn: tin "Gửi lỗi" ngay, page được gia hạn trong vài giây và về `active`, gửi lại thì khách nhận 1 lần. (C) Zalo từ chối refresh token: page `token_invalid` kèm lý do, không gia hạn nữa. Cuối bài page trở lại như cũ |
| `failure/` | T40 `t40-messenger.ps1` | Page Facebook trên Messenger (ADR-030), sự kiện do bộ giả lập Messenger của `mtm-sim` gửi, ký như Meta. (A) Kết nối: token không phải của page bị từ chối, token của page thì page được đăng ký vào webhook; Meta kiểm webhook (`GET`) nhận đúng challenge, sai verify token thì 403. (B) Chữ (tiếng Việt, emoji), ảnh, sticker, tin trả lời một tin khác, mỗi sự kiện Meta gửi 2 lần: mỗi tin lưu 1 lần, ảnh và sticker được lưu. (C) Sai chữ ký: 401, không lưu gì. (D) Trả lời từ MTMPage: gửi 1 lần, tin quay về không hiện lần hai. (E) Nhân viên gõ ở hộp thư của Meta: hiện 1 lần, không có người gửi. (F) Đã xem đến thời điểm hiện tại: tin trả lời thành đã xem. (G) Tên khách lấy từ Messenger. (H) Mất phản hồi khi gửi: tìm thấy trong hội thoại, khách nhận 1 lần. (I) Khách nhắn đã 25 giờ: Meta từ chối, nhân viên đọc được lý do. (J) Meta không nhận token nữa: page `token_invalid`, kết nối lại bằng token mới thì gửi được. (K) Một tin 12 ảnh: vẫn lưu, 9 ảnh đầu như khách gửi, cái thứ 10 là "không hỗ trợ". Cuối bài page bị xóa, webhook tắt |
| `failure/` | T41 `t41-operations.ps1` | Số liệu vận hành (`mtm-api ops`): đọc được trên schema thật, thấy API dừng và báo hồi phục khi API chạy lại |
| `failure/` | T42 `t42-dlq-replay.ps1` | Job hết lượt thử (DLQ): tin không được lưu dù webhook gửi lại; `mtm-api jobs failed` liệt kê job, `jobs replay ID` lưu tin đúng 1 lần, sau đó job không còn trong danh sách; `replay` không có id thì báo lỗi |
| `failure/` | T43 `t43-echo-wait.ps1` | Tin shop gửi chờ echo của một tin trả lời đang gửi không giữ suất của worker: 150 tin chờ (hơn `WORKER_CONCURRENCY`) mà tin khách gửi ngay sau vẫn được lưu ngay; job chờ được trả về hàng đợi, không tốn lượt thử; sau 20 giây mọi tin được giữ lại để đối chiếu (`shop_message_review`), không vào DLQ |
| `failure/` | T44 `t44-visibility-reads.ps1` | Chia hội thoại bật, 30 nhân viên mỗi người một WebSocket: cài đặt chia hội thoại được đọc chung một lần cho mọi người (tối đa 10 giây một lần), không phải mỗi tab 10 giây một lần (7 câu SQL); khi cài đặt đổi (sự kiện `assignment.changed`) chỉ đọc lại một lần, không phải mỗi tab một lần |
| `load/` | `bench-stages.ps1 [-Rate 100] [-Repeat 1]` | Độ trễ từng chặng (enqueue, chờ hàng đợi, chờ gom lô, ghi DB, outbox, WebSocket) và tải PG theo nhóm (queue, nghiệp vụ, kiểm tra khóa ngoại, outbox) |
| `load/` | `bench-batch-sweep.ps1` | Quét `FLUSH_INTERVAL_MS` (0 = thích ứng, 20, 50, 100, 200) và `BATCH_SIZE` (25 → 500) |
| `load/` | `bench-ingest.ps1` | Phía nhận webhook (tắt worker): `notify` (cách cũ), `commit_delay`, `redis_wakeup` (mặc định hiện tại), `synchronous_commit=off` (chỉ tham chiếu), có lấy mẫu wait events của PG. Nên dọn `apalis.jobs` trước khi đo |
| `load/` | `bench-drain.ps1 [-Repeat 3]` | Thông lượng worker (xả hàng đợi 5000 tin) |
| `load/` | `bench-normal.ps1` | Tải Normal 50 tin/s có client WebSocket, so với mục tiêu: webhook p95, UI p95, DB p95 |
| `load/` | `bench-resources.ps1 [-Rate 150] [-Repeat 3]` | RAM và CPU của `mtm-api`, `mtm-worker` lúc rảnh và lúc có tải. CPU tính theo % một core |
| `k6/` | `run-mixed.ps1 [-Rate 50] [-Duration 5m] [-Agents 100] [-Ws 20]` | Tải hỗn hợp bằng k6 (`winget install GrafanaLabs.k6`): webhook nhận tin, **cùng lúc** nhân viên làm việc trên inbox (danh sách, bộ đếm chưa đọc, lịch sử, đánh dấu đã đọc, 20% lượt có trả lời) và client WebSocket. Có ngưỡng p95 cho từng loại request, sau đó `mtm-sim verify --reads` kiểm tra không mất, không trùng tin. Chạy dài (soak): `-Duration 1h` |

Khi `-Repeat` lớn hơn 1, bảng tổng kết lấy trung vị (median) của các lần chạy. Kết quả đầy đủ lưu CSV ở `backend/runs/`.
| `integration/` | | Test Rust nằm cạnh crate: `cargo test --workspace -- --include-ignored` (cần Docker) |

Nền tảng giả (`mtm-sim platform`) còn có **API kiểu Zalo OA**, viết theo tài liệu của Zalo: gửi tin, tải ảnh và file lên, lịch sử, thông tin khách, token và sự kiện webhook có chữ ký. Khác với `/send`, phần này không chống trùng, báo lỗi bằng trường `error` trong HTTP 200, và chỉ gửi lại webhook khi không mở được kết nối. Điều khiển qua `POST /admin/zalo/message` (giả khách nhắn, kèm ảnh, sticker, tin được trả lời; có `adminId` là nhân viên gõ ở trang OA của Zalo), `POST /admin/zalo/replay` (Zalo gửi lại sự kiện của một tin), `POST /admin/zalo/receipt` (khách đã nhận, đã xem), `POST /admin/zalo/config` và `GET /admin/zalo/state`. Worker dùng API này cho các kênh có trong `ZALO_ACCESS_TOKENS` và cho page kết nối bằng `mtm-api page connect`.

### Bộ test riêng (nên dùng khi đang làm việc trên bộ chính)

Các bài test đổi cài đặt (chia hội thoại, nhãn...), tắt API và worker, tắt cả PostgreSQL (T04) lẫn Redis (T14). Chạy trên bộ chính thì dữ liệu và cài đặt đang dùng bị đụng tới. `scripts/test-stack.ps1` dựng một bộ riêng chạy song song:

| | Bộ chính | Bộ test |
|---|---|---|
| PostgreSQL | `mtmpage_poc_pg` :55432, DB `mtmpage` | `mtmpage_test_pg` :55433, DB `mtmpage_stack`, làm lại mỗi lần `start` |
| Redis | `mtmpage_poc_redis` :56379 | `mtmpage_test_redis` :56380 (pub/sub của Redis không tách theo db, nên phải là Redis khác) |
| API, nền tảng giả, web | :3001, :3002, :3000 | :3101, :3102, :3100 |
| File chạy | `backend/target/release` | `backend/target/stack/release` (build riêng, bộ chính đang chạy không khóa file) |
| Log, media | `backend/logs`, `backend/media` | `backend/logs/stack`, `backend/media-stack` |

```powershell
.\scripts\test-stack.ps1 start                                   # build, DB mới, chạy API + worker + nền tảng giả
.\scripts\test-stack.ps1 run tests\failure\t36-assignment.ps1    # một bài
.\scripts\test-stack.ps1 run core                                # hoặc all: tests\run-all.ps1
.\scripts\test-stack.ps1 e2e assignment.spec.ts                  # test trình duyệt, web chạy ở :3100
.\scripts\test-stack.ps1 stop
```

Hai container của bộ test thuộc profile `test` của docker compose nên `docker compose up` thường không bật chúng. Test Rust (`cargo test`) đã dùng DB riêng `mtmpage_test` từ trước.

Script đặt các biến mà `scripts/lib.ps1`, `apps/web/e2e` và backend đọc: `MTM_BIN`, `MTM_API`, `MTM_PLATFORM`, `MTM_DB`, `MTM_PG`, `MTM_REDIS`, `MTM_LOGS`, `MTM_WEB`, `MTM_NEXT_DIR` cùng `DATABASE_URL`, `REDIS_URL`, `API_BIND`, `PLATFORM_URL`... Các bài chỉ tắt API, worker chạy từ `MTM_BIN` và nền tảng giả trên cổng của `MTM_PLATFORM`, nên bộ chính không bị ảnh hưởng.

Mỗi bài thoát với exit code 0 (PASS) hoặc 1 (FAIL). Log nằm ở `backend/logs/`, tập ID đã nhận 200 ở `backend/runs/<run>/accepted.txt`.

## Chạy trên CI

Workflow [`.github/workflows/e2e.yml`](../.github/workflows/e2e.yml) chạy chính các script này trên Ubuntu với PowerShell 7: `docker compose up`, build release, `scripts/start-all.ps1 -NoBuild -NoStickers`, rồi `tests/run-all.ps1`. Mỗi lần push lên `main` và mỗi pull request chạy bộ chính (`-Only core`); mỗi đêm (02:00 giờ Việt Nam) và khi bấm chạy tay thì chạy toàn bộ. Khi có bài FAIL, log trong `backend/logs/` và `backend/runs/` được lưu lại thành artifact 7 ngày.

Vì vậy script phải chạy được cả trên Windows PowerShell 5.1 lẫn PowerShell 7 trên Linux. Khi viết bài mới, dùng các biến và hàm của `scripts/lib.ps1` thay cho thứ chỉ có trên Windows:

| Thay cho | Dùng |
|---|---|
| `curl.exe` | `& $Curl` |
| `-o NUL` | `-o $NullOut` |
| `"$Bin\mtm-sim.exe"`, `mtm-api.exe`, `mtm-worker.exe` | `$SimExe`, `$ApiExe`, `$WorkerExe` |
| `cmd /c "..."` | `Invoke-Shell "..."` |
| `Start-Process ... -WindowStyle Hidden` | `Start-Hidden` (hoặc splat `@Hidden`) |
| Đường dẫn truyền cho chương trình ngoài (curl, node, ffmpeg) | `Join-Path`, không ghép bằng `\` |

Trong `Start-Job`, script block không thấy biến của script: truyền `$SimExe` qua `-ArgumentList` như các bài hiện có.

## Test trình duyệt (Playwright)

Các luồng chính chạy trên trình duyệt thật, với stack thật: `apps/web/e2e/*.spec.ts`. Cần stack đang chạy (`scripts\start-all.ps1`); web app được tự bật nếu cổng 3000 chưa có.

```powershell
pnpm --filter mtm-web exec playwright install chromium   # một lần
pnpm --filter mtm-web e2e                                 # chạy ẩn
pnpm --filter mtm-web e2e --headed                        # xem trình duyệt chạy
```

| File | Luồng |
|---|---|
| `auth.spec.ts` | Sai mật khẩu bị từ chối; chưa đăng nhập thì về trang đăng nhập rồi quay lại đúng trang; đăng xuất |
| `chat.spec.ts` | Tin khách hiện ngay (realtime); trả lời đi qua nền tảng giả thành Đã gửi → Đã xem; Shift+Enter; tin bị từ chối hiện "Gửi lỗi" và bỏ qua được; trích dẫn; tin nháp giữ khi đổi hội thoại |
| `assignment.spec.ts` | Trưởng nhóm chia hội thoại ở tab "Chia hội thoại"; nhân viên chỉ thấy hội thoại được chia; nhân viên không vào được cài đặt chia. Cài đặt cũ được trả lại khi xong |
| `shifts.spec.ts` | Giám đốc tạo cấu hình Chia theo ca: chọn page, tích nhân viên, thêm "Ca sáng" Thứ 2 - Thứ 6 có nhân viên đó, thêm một ngày nghỉ, lưu; API trả lại đúng ca và ngày nghỉ. Cài đặt cũ được trả lại khi xong |

Test tự tạo tài khoản `e2e-director`, `e2e-agent` và khách có mã ngẫu nhiên, nên chạy được trên DB đang dùng. Trên CI, workflow E2E chạy bộ này trước `run-all.ps1`.
