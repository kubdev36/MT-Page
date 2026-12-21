# Triển khai bằng Docker

Cả hệ thống chạy trên một máy chủ Linux có Docker: nginx (https) → web (Next.js) và API → PostgreSQL, Redis, MinIO; worker chạy hàng đợi, gửi tin, tải ảnh và file. Chỉ nginx mở ra ngoài (cổng 80, 443). Các dịch vụ khác chỉ nói chuyện với nhau trong mạng riêng của Docker.

| Image | Dockerfile | Trong image |
|---|---|---|
| `mtm-api` | [backend/Dockerfile](../backend/Dockerfile) (`--target api`) | `mtm-api`: HTTP, WebSocket, `migrate`, `staff` |
| `mtm-worker` | [backend/Dockerfile](../backend/Dockerfile) (`--target worker`) | `mtm-worker` và ffmpeg (đổi tin thoại AMR sang MP3) |
| `mtm-web` | [apps/web/Dockerfile](../apps/web/Dockerfile) | Bản build standalone của Next.js |

Các image chạy bằng user thường (không phải root) và không chứa mã nguồn, Rust, pnpm hay secret.

## Cần có

- Máy chủ Linux, Docker Engine 24 trở lên (có `docker compose`), tối thiểu 2 CPU và 4 GB RAM. Build image Rust cần khoảng 3 GB RAM. Máy yếu hơn thì build ở nơi khác (CI) rồi chỉ kéo image về.
- Một tên miền trỏ về máy chủ, và chứng chỉ https cho tên miền đó.

## Chạy lần đầu

Tất cả lệnh chạy từ thư mục gốc của repo.

```bash
# 1. Cấu hình: điền mật khẩu, khóa, tên miền
cp deploy/.env.production.example deploy/.env
nano deploy/.env

# 2. Chứng chỉ https: deploy/certs/fullchain.pem và deploy/certs/privkey.pem
#    (Let's Encrypt: certbot certonly --standalone -d chat.example.vn, rồi chép hai file trên vào)

# 3. Build và chạy. Lần đầu mất khoảng 10-15 phút (build Rust)
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env up -d --build

# 4. Tạo tài khoản đăng nhập đầu tiên (hỏi mật khẩu)
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env run --rm api mtm-api staff add admin "Quản trị"
```

Mở `https://<DOMAIN>` và đăng nhập.

Thứ tự khởi động do compose lo: PostgreSQL → `migrate` (cập nhật schema rồi dừng) → API và worker → web → nginx. API và worker chỉ chạy khi `migrate` thành công.

## Cập nhật lên bản mới

```bash
git pull
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env up -d --build
```

`migrate` chạy lại trước khi API và worker mới khởi động. Muốn giữ được bản cũ để quay lại, đặt `TAG` khác nhau cho mỗi lần build (ví dụ `TAG=2026-12-21` trong `deploy/.env`). Khi cần quay lại, đặt `TAG` về bản cũ rồi `up -d` (không `--build`). Lưu ý: migration chỉ đi tới, nên quay lại bản cũ chỉ an toàn khi bản mới chưa đổi schema.

## Vận hành

| Việc | Lệnh (thêm `-f deploy/docker-compose.prod.yml --env-file deploy/.env` sau `docker compose`) |
|---|---|
| Xem trạng thái | `docker compose ps` |
| Xem log | `docker compose logs -f api worker` (log JSON, mỗi file tối đa 20 MB × 5) |
| Đổi mật khẩu nhân viên | `docker compose run --rm api mtm-api staff password <tên>` |
| Kiểm tra kho ảnh, file | `docker compose run --rm api mtm-api media check` |
| Sao lưu DB | `docker compose exec postgres pg_dump -U mtm -Fc mtmpage > backup-$(date +%F).dump` |
| Tắt | `docker compose down` (dữ liệu nằm trong volume `pg_data`, `minio_data`, không mất) |

**Sao lưu chưa tự động.** Nên đặt lịch (cron) chạy lệnh sao lưu DB mỗi ngày và chép file ra ngoài máy chủ. Ảnh, file trong MinIO cũng cần sao lưu (ví dụ `mc mirror`), hoặc dùng bucket của nhà cung cấp cloud có sẵn sao lưu.

## An toàn

- `APP_ENV=production` đã được đặt sẵn: API và worker **không khởi động** khi cấu hình chưa an toàn (cookie không https, `WEB_ORIGINS` sai, mật khẩu thử, webhook giả bật) và báo hết những gì cần sửa.
- Webhook giả (`/webhooks/mock`) tắt. Khi có webhook Zalo thật, nginx đã chuyển `/webhooks/` thẳng vào API, có giới hạn tần suất.
- nginx giới hạn đăng nhập 10 lần mỗi phút mỗi địa chỉ (API còn đếm sai mật khẩu riêng), và gửi HSTS.
- `deploy/.env` và `deploy/certs/` không bao giờ vào git (`deploy/.gitignore`) hay vào image (`.dockerignore`). Ai đọc được `deploy/.env` là đọc được mọi mật khẩu: chỉ người vận hành được đọc (`chmod 600 deploy/.env`).
- **TRUSTED_PROXIES** đặt sẵn là địa chỉ cố định của nginx (`172.30.0.10`) và web (`172.30.0.11`) trong mạng riêng, để API biết đúng địa chỉ người đăng nhập. Đổi dải mạng trong compose thì đổi cả hai.

## Chạy thử trên máy (chứng chỉ tự ký)

```bash
mkdir -p deploy/certs
docker run --rm -v "$PWD/deploy/certs:/certs" alpine/openssl req -x509 -newkey rsa:2048 -nodes -days 30 \
  -subj "/CN=localhost" -keyout /certs/privkey.pem -out /certs/fullchain.pem
# deploy/.env: DOMAIN=localhost, các mật khẩu bất kỳ (không phải poc/mtm-local-secret)
```

Trình duyệt sẽ cảnh báo chứng chỉ tự ký; bấm tiếp tục. Cổng 80 và 443 của máy phải đang trống.
