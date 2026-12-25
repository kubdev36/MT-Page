# Theo dõi vận hành và đối soát tin

`monitor` trong compose production chạy `mtm-api ops watch` mỗi 60 giây. Không mở thêm cổng mạng và không ghi nội dung tin, thông tin khách hoặc token vào kết quả.

```sh
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env logs -f monitor
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env run --rm -e OPS_API_URL=http://api:3001 api mtm-api ops check
```

`ops check` in JSON `ops.snapshot`, thoát 0 khi không có cảnh báo, khác 0 khi có cảnh báo hoặc không kiểm tra được. Đặt `OPS_API_URL=http://api:3001` khi chạy bên trong mạng Docker (dịch vụ monitor đặt sẵn); mặc định là `http://127.0.0.1:3001`. `watch` có thêm danh sách `recovered` khi lỗi trước đó hết. Có thể đưa JSON vào hệ thống thu thập log; chưa cấu hình gửi email/chat cho người trực.

| Mã | Điều kiện | Xử lý |
|---|---|---|
| database_unavailable | Không lấy được số liệu trong thời hạn | Kiểm tra PostgreSQL, migration, kết nối |
| api_unavailable | Readiness không đạt hoặc không trả lời | Kiểm tra API và PostgreSQL |
| redis_or_health_unavailable | Redis lỗi hoặc báo cáo readiness không hợp lệ | Kiểm tra Redis; tin vẫn có thể được ghi DB |
| jobs_failed | Có job hết lượt thử | Xem `mtm-api jobs failed` và log worker, sửa nguyên nhân rồi cho chạy lại (mục bên dưới) |
| jobs_stalled | Job đến hạn tồn quá 120 giây | Kiểm tra worker, khóa và tải DB |
| outbox_stalled | Event chưa publish tồn quá 60 giây | Kiểm tra dispatcher và Redis |
| replies_failed / replies_unknown | Có tin lỗi/chưa rõ chưa được xử lý | Mở bộ lọc tin lỗi, đối chiếu nền tảng trước khi gửi lại |
| replies_stalled | Tin đang gửi quá 300 giây | Kiểm tra giới hạn nền tảng, token, sender |
| shop_review_pending | Có sự kiện shop chưa phân biệt được với echo | Dùng lệnh review bên dưới |
| pages_unhealthy | Page kết nối lỗi hoặc token hết hạn | Kiểm tra trạng thái kết nối và gia hạn token |

Các ngưỡng là mặc định ban đầu; không phải cam kết SLA. Monitor phụ thuộc máy chủ đang chạy: để phát hiện cả máy chủ chết cần bộ giám sát bên ngoài. Chưa có cảnh báo qua email/chat hoặc dashboard.

## Job hết lượt thử (DLQ)

Job của một tin khách thử lại sau mỗi lần lỗi, chờ tăng dần từ 0,5 đến 20 giây, tổng cộng hơn 2 phút với `QUEUE_MAX_ATTEMPTS=10`. Lỗi lâu hơn thế (PostgreSQL dừng lâu, lỗi dữ liệu) thì job nằm lại với trạng thái `Failed`: tin chưa được lưu, và nền tảng gửi lại cũng chỉ bị coi là trùng. Job không bị xóa khi dọn job đã xong.

```sh
mtm-api jobs failed                 # tối đa 100 job, cũ nhất trước, kèm lỗi lần cuối
mtm-api jobs replay <JOB_ID>        # thêm một lượt thử đầy đủ cho một job
mtm-api jobs replay --all --yes     # cho mọi job hết lượt thử
```

Chỉ cho chạy lại sau khi đã sửa nguyên nhân, nếu không job sẽ lại hết lượt. Chạy lại không tạo tin trùng: tin đã lưu trước đó bị khóa `(channel, external_message_id)` chặn lại.

## Sự kiện shop chưa phân loại được

Mã tin nền tảng khớp mới xác nhận là echo. Nội dung giống nhau hoặc cùng có file chỉ là dấu hiệu mơ hồ. Sự kiện mơ hồ được giữ nguyên trong `shop_message_review`, không bị xóa khi dọn job đã xong. Worker kiểm tra mỗi 10 giây, tối đa 50 bản ghi mỗi lượt, mỗi bản ghi được xét lại sau ít nhất 30 giây; khi đã xác nhận được thì giữ dấu vết `resolution` và `resolved_at`.

Một sự kiện của shop chỉ bị giữ vì giống một tin "Chưa rõ đã gửi" khi cùng hội thoại, cùng nội dung (hoặc cả hai đều có file), tin đó chưa bị "Bỏ qua", và sự kiện được gửi trong khoảng từ 5 phút trước tới 15 phút sau lúc tin đó được gửi. Ngoài khoảng ấy, cùng nội dung là tin mới của shop ("Dạ" một ngày sau không phải là tin cũ). Sự kiện bị giữ gắn với tin đó. Nhân viên bấm "Đã gửi" ở tin đó thì sự kiện được nhận là echo của nó (`confirmed_echo_by_agent`), không hiện thành tin thứ hai, kể cả sự kiện bị giữ từ lúc tin còn đang gửi. Bấm "Bỏ qua" thì chưa biết tin có tới hay không, nên sự kiện đã bị giữ chờ người vận hành quyết định (xét lại mỗi giờ), trừ khi nó hóa ra là echo của một tin khác cùng nội dung. Sự kiện tới sau lúc bấm "Bỏ qua" thì được lưu là tin của shop. Với Messenger, echo mang mã của tin ta gửi (`metadata`), nên được khớp chính xác và tự xác nhận tin "Chưa rõ đã gửi" mà không cần ai bấm; sự kiện Messenger không có mã đó (nhân viên gửi từ hộp thư của Page) không bao giờ bị giữ.

```sh
mtm-api review list
mtm-api review show 123
mtm-api review retry
# Chỉ sau khi đối chiếu và xác nhận đây là tin riêng từ nền tảng:
mtm-api review store 123 --yes
```

`show` chứa nội dung và payload gốc: chỉ dùng trong terminal của người có quyền vận hành. `store` vẫn kiểm tra mã nền tảng đã biết, không tạo lại echo đã được xác nhận. Các lệnh sửa không được mở qua HTTP. Tin còn mơ hồ chưa xuất hiện như tin riêng trong inbox; theo dõi cảnh báo để xử lý. URL media trong sự kiện có thể hết hạn nếu chờ đối soát quá lâu.

Migration của đợt này chỉ thêm bảng, cột (`shop_message_review.suspected_reply_id`, `pages.renewing_until`) và index, không đổi hay xóa gì. Cần chạy migrate trước khi bật API/worker mới. Chưa triển khai các thay đổi lên máy chủ production.
