# Triển khai bằng Docker

Cả hệ thống chạy trên một máy chủ Linux có Docker: nginx (https) → web (Next.js) và API → PostgreSQL, Redis, MinIO; worker chạy hàng đợi, gửi tin, tải ảnh và file. Chỉ nginx mở ra ngoài (cổng 80, 443). Các dịch vụ khác chỉ nói chuyện với nhau trong mạng riêng của Docker.

| Image | Dockerfile | Trong image |
|---|---|---|
| `mtm-api` | [backend/Dockerfile](../backend/Dockerfile) (`--target api`) | `mtm-api`: HTTP, WebSocket, `migrate`, `staff` |
| `mtm-worker` | [backend/Dockerfile](../backend/Dockerfile) (`--target worker`) | `mtm-worker` và ffmpeg (đổi tin thoại AMR sang MP3) |
| `mtm-web` | [apps/web/Dockerfile](../apps/web/Dockerfile) | Bản build standalone của Next.js |

Các image chạy bằng user thường (không phải root) và không chứa mã nguồn, Rust, pnpm hay secret.

## Cần có

- Máy chủ Linux, Docker Engine 24 trở lên (có `docker compose`), tối thiểu 2 CPU và 4 GB RAM. Build image Rust cần khoảng 3 GB RAM: nên kéo image CI đã build (xem "Cập nhật lên bản mới") thay vì build trên máy chủ.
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

# 4. Tạo tài khoản đăng nhập đầu tiên (hỏi mật khẩu), rồi cho nó mọi quyền
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env run --rm api mtm-api staff add admin "Quản trị"
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env run --rm api mtm-api staff role admin director
```

Mở `https://<DOMAIN>` và đăng nhập bằng `admin`. Tài khoản mới tạo bằng lệnh là nhân viên thường (`agent`), không quản lý được ai: bước `staff role ... director` cho tài khoản đầu tiên mọi quyền, kể cả tạo nhân viên và phân quyền. Các tài khoản sau tạo trên giao diện ở **Cài đặt › Nhân viên**.

Thứ tự khởi động do compose lo: PostgreSQL → `migrate` (cập nhật schema rồi dừng) → API và worker → web → nginx. API và worker chỉ chạy khi `migrate` thành công.

## Cập nhật lên bản mới

**Cách nên dùng: kéo image CI đã build**, không build trên máy chủ. Mỗi commit vào `main`, CI đẩy ba image lên `ghcr.io/<chủ repo>/` với tag là mã commit. Tag `latest` chỉ chuyển sang image của một commit khi mọi kiểm tra của commit đó đều đạt (CI, E2E, Docker kèm smoke test) và commit đó vẫn là đầu `main` (`.github/workflows/latest.yml`), nên có thể chậm hơn tag mã commit đến khoảng một giờ. Máy chủ 4 GB đang chạy PostgreSQL mà build Rust (cần khoảng 3 GB) thì có thể hết RAM, và kernel có thể giết chính PostgreSQL.

```bash
# Một lần: đăng nhập ghcr bằng token GitHub chỉ có quyền read:packages
echo "$GHCR_TOKEN" | docker login ghcr.io -u <tài khoản GitHub> --password-stdin
# deploy/.env: IMAGE_PREFIX=ghcr.io/<chủ repo>/ và TAG=<mã commit đầy đủ của bản muốn chạy>
git pull
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env pull migrate api worker monitor web
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env up -d --no-build
docker image prune -f   # image cũ không còn dùng
```

Không dùng ghcr thì build ngay trên máy chủ (`IMAGE_PREFIX` để trống):

```bash
git pull
docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env up -d --build
docker builder prune -f --filter until=168h   # bộ đệm build Rust lớn dần sau mỗi lần build
```

nginx tự tìm lại địa chỉ mới của API sau khi container được tạo lại, không cần khởi động lại nginx.

**Kiểm tra cả bộ production trước khi lên máy chủ**: `deploy/smoke-test.sh` chạy đúng file compose, nginx và `backup.sh` này với mật khẩu, chứng chỉ, volume tạm (cổng 18443), rồi kiểm tra: mọi dịch vụ khỏe, https tới web và webhook tới API, nginx vẫn tới được API sau khi API được tạo lại với địa chỉ mới, sao lưu rồi khôi phục đè lên database đang chạy. Xong thì xóa sạch. CI chạy nó ở mỗi pull request (job `stack` trong `.github/workflows/docker.yml`). Trên máy: `TAG=<tag image có sẵn> deploy/smoke-test.sh`, hoặc để trống `TAG` để build.

`migrate` chạy lại trước khi API và worker mới khởi động. Muốn giữ được bản cũ để quay lại, mỗi lần dùng một `TAG` khác nhau (mã commit khi kéo từ ghcr; khi tự build thì ví dụ `TAG=2026-12-21`). Mặc định `latest` thì bản mới ghi đè bản cũ, không còn gì để quay lại. Khi cần quay lại, đặt `TAG` về bản cũ rồi `up -d` (không `--build`). Migration chỉ đi tới: bản cũ để nguyên các migration của bản mới mà nó không biết (log `migrate.newer`) rồi chạy trên schema đó, nên quay lại chỉ an toàn khi các migration mới chỉ thêm bảng, cột hoặc index, không đổi hay xóa (quy ước của dự án). Bản build trước ngày 25/12/2026 chưa biết bỏ qua như vậy: `migrate` của nó báo lỗi "previously applied but missing" và API, worker không chạy; khi đó quay lại bằng `up -d --no-deps api worker web`.

**Bộ nhớ PostgreSQL**: mặc định cho máy chủ 4 GB RAM (`shared_buffers` 1GB, `effective_cache_size` 3GB). Máy lớn hơn thì đặt `PG_SHARED_BUFFERS` khoảng 1/4 RAM và `PG_EFFECTIVE_CACHE_SIZE` khoảng 3/4 RAM trong `deploy/.env`, rồi `up -d postgres` (PostgreSQL khởi động lại, mất vài giây).

## Vận hành

| Việc | Lệnh (thêm `-f deploy/docker-compose.prod.yml --env-file deploy/.env` sau `docker compose`) |
|---|---|
| Xem trạng thái | `docker compose ps` |
| Xem log | `docker compose logs -f api worker` (log JSON, mỗi file tối đa 20 MB × 5) |
| Đổi mật khẩu nhân viên | `docker compose run --rm api mtm-api staff password <tên>` |
| Kiểm tra kho ảnh, file | `docker compose run --rm api mtm-api media check` |
| Xem các page và trạng thái kết nối | `docker compose run --rm api mtm-api page list` |
| Kết nối một Zalo OA bằng tay, khi chưa dùng được Cài đặt › Danh sách pages (token gõ vào khi được hỏi) | `docker compose run --rm api mtm-api page connect <mã page> --platform zalo_oa --external-id <mã OA>` |
| Ngắt kết nối một page | `docker compose run --rm api mtm-api page disconnect <mã page>` |
| Sao lưu DB ngay | `docker compose exec backup /bin/sh /backup.sh now` |
| Xem các bản sao lưu | `docker compose exec backup /bin/sh /backup.sh list` |
| Tắt | `docker compose down` (dữ liệu nằm trong volume `pg_data`, `minio_data`, không mất) |

## Sao lưu

Dịch vụ `backup` sao lưu **database** mỗi đêm lúc 2 giờ sáng (giờ Việt Nam) vào `deploy/backups/` trên máy chủ, giữ 14 bản gần nhất. Bản cũ hơn tự xóa.

- Mỗi bản được kiểm tra đọc được (`pg_restore --list`) rồi mới giữ. Sao lưu lỗi thì không để lại file dở, các bản cũ còn nguyên, và log ghi `backup: ERROR` (`docker compose logs backup`). Hôm sau thử lại.
- Không làm chậm hệ thống: `pg_dump` đọc trên một ảnh chụp dữ liệu, không khóa bảng. Khoảng 100 nghìn tin nhắn: vài giây, khoảng 12 MB mỗi bản.
- File sao lưu chứa **toàn bộ dữ liệu** (tin nhắn, khách, tài khoản): chỉ root đọc được, và `deploy/backups/` không vào git.
- Đổi giờ, số bản giữ: `BACKUP_TIME_UTC` (mặc định `19:00` UTC = 2 giờ sáng Việt Nam), `BACKUP_KEEP` trong `deploy/.env`.

**Chép ra ngoài máy chủ.** Bản sao lưu nằm trên cùng máy chủ: hỏng ổ, VPS bị xóa hay hết hạn là mất cả bản sao lưu. Nên chép `deploy/backups/` ra nơi khác mỗi ngày, ví dụ bằng `rclone` (Google Drive, S3...) trong cron của máy chủ, chạy sau giờ sao lưu:

```bash
# crontab -e trên máy chủ (rclone đã cấu hình remote "drive"): 3 giờ sáng giờ Việt Nam
0 20 * * * rclone copy /đường/dẫn/MT-Page/deploy/backups drive:mtm-backups --max-age 48h
```

**Ảnh và file** (MinIO) không nằm trong bản sao lưu: chúng nặng, sao lưu trên cùng máy chỉ tốn gấp đôi ổ đĩa. Khi có nơi lưu trữ ngoài, đồng bộ chúng ra đó (`mc mirror`), hoặc chuyển sang bucket của nhà cung cấp cloud có sẵn sao lưu.

### Khôi phục

Thay **toàn bộ** database bằng một bản sao lưu. Dữ liệu sau thời điểm của bản đó sẽ mất.

```bash
docker compose exec backup /bin/sh /backup.sh list                      # chọn bản
docker compose stop api worker monitor
docker compose exec backup /bin/sh /backup.sh restore mtmpage-20261221-190000.dump --yes
docker compose start api worker monitor
```

Bản sao lưu từ máy khác: chép vào `deploy/backups/` rồi làm như trên.

Bản sao lưu được khôi phục vào một database tạm trước (`mtmpage_restoring`), trọn vẹn hoặc không gì cả. File hỏng hay hết ổ đĩa giữa chừng thì database đang dùng không bị đụng tới, log ghi `restore failed`. Khôi phục xong mới đổi tên: database cũ được giữ lại với tên `mtmpage_before_<giờ>` (log in lệnh xóa). Lúc đổi tên, các kết nối còn sót bị ngắt và script chờ chúng đóng hẳn, thử lại tối đa 5 lần. Nếu vẫn không đổi được tên thì database đang dùng được mở lại y như cũ, bản vừa khôi phục nằm ở `mtmpage_restoring`, log ghi `names not swapped`. Kiểm tra xong thì xóa nó để lấy lại chỗ trên ổ đĩa. Vì vậy cần trống trên ổ khoảng bằng dung lượng database.

Sau khi khôi phục:

- Những ai đăng nhập sau thời điểm của bản sao lưu phải đăng nhập lại.
- Ảnh và file gửi sau thời điểm đó vẫn nằm trong MinIO nhưng không còn tin nhắn nào trỏ tới. Ngược lại, nếu MinIO cũng mất, tin cũ sẽ hiện ảnh hỏng.

**Sau mọi lần PostgreSQL dừng quá 2 phút** (nâng cấp, khôi phục, đầy ổ đĩa): tin khách đến trong lúc đó đã hết lượt thử và nằm chờ. Xem `docker compose run --rm api mtm-api jobs failed`, rồi `mtm-api jobs replay --all --yes` (xem [OPERATIONS.md](OPERATIONS.md#job-hết-lượt-thử-dlq)). Không làm bước này thì những tin đó không bao giờ vào hộp thư.

### Diễn tập khôi phục (nên làm mỗi tháng)

Một bản sao lưu chỉ đáng tin khi đã khôi phục được. Cách dưới khôi phục bản mới nhất vào một Postgres **tạm**, tách riêng: database đang chạy không bị đụng tới, không phải dừng gì. Chạy trong `deploy/`:

```bash
F=$(ls -1t backups/mtmpage-*.dump | head -1); echo "$F"
docker run -d --name restore-test -e POSTGRES_PASSWORD=test postgres:16-alpine
until docker exec restore-test pg_isready -U postgres -d postgres >/dev/null 2>&1; do sleep 1; done; sleep 2
docker exec restore-test createdb -U postgres mtmpage
docker cp "$F" restore-test:/tmp/backup.dump
docker exec restore-test pg_restore -U postgres --no-owner -d mtmpage /tmp/backup.dump
docker exec restore-test psql -U postgres -d mtmpage -c "select (select count(*) from conversations) hoi_thoai, (select count(*) from messages) tin_nhan, (select count(*) from staff) nhan_vien, (select max(received_at) from messages) tin_moi_nhat"
docker rm -f restore-test
```

Đạt khi `pg_restore` không báo lỗi, các con số gần với số thật trên giao diện, và `tin_moi_nhat` là ngay trước giờ sao lưu.

Đã diễn tập ngày 21/12/2026 với một bản sao dữ liệu dev: 922 hội thoại, 18.425 tin nhắn, file 2,2 MB. Sao lưu bằng `backup.sh now`, sau đó cố ý xóa ghi chú, đổi tên nhân viên và thêm một bảng. Chạy `backup.sh restore` mất khoảng 10 giây. Số dòng của cả 29 bảng khớp với lúc sao lưu, các thay đổi sau thời điểm sao lưu đều mất đúng như mong muốn, và `mtm-api migrate` cùng `mtm-api staff list` chạy bình thường trên database vừa khôi phục.

## An toàn

- `APP_ENV=production` đã được đặt sẵn: API và worker **không khởi động** khi cấu hình chưa an toàn (cookie không https, `WEB_ORIGINS` sai, thiếu `TRUSTED_PROXIES`, mật khẩu thử, webhook giả bật) và báo hết những gì cần sửa.
- Webhook giả (`/webhooks/mock`) tắt. Webhook Zalo (`/webhooks/zalo_oa`) bật khi đặt `ZALO_APP_ID` và `ZALO_OA_SECRET_KEY`; nginx chuyển `/webhooks/` thẳng vào API, có giới hạn tần suất. Ở trang của ứng dụng Zalo, đặt địa chỉ webhook là `https://<tên miền>/webhooks/zalo_oa` và bật các sự kiện tin nhắn của người dùng, của OA, đã nhận và đã xem.
- Kết nối Zalo OA từ giao diện (Cài đặt › Danh sách pages, chỉ Giám đốc) cần `ZALO_APP_ID`, `ZALO_APP_SECRET` và `CHANNEL_SECRET_KEY`; thiếu `ZALO_OA_SECRET_KEY` thì page vẫn kết nối được nhưng không nhận được tin mới. Ở trang của ứng dụng Zalo, đặt Callback URL là `https://<tên miền>/settings/pages/zalo` và xác thực tên miền. Khi Zalo không gia hạn được mã truy cập, page hiện "Cần kết nối lại": Giám đốc bấm Kết nối lại và cấp quyền lại trên Zalo.
- nginx giới hạn đăng nhập 10 lần mỗi phút mỗi địa chỉ, và gửi HSTS. API còn đếm sai mật khẩu riêng, trong 15 phút: 10 lần cho một tên đăng nhập từ một địa chỉ, 50 lần từ một địa chỉ, 100 lần cho một tên đăng nhập từ mọi nơi. Vì đếm theo địa chỉ, người lạ biết tên đăng nhập không khóa được chủ tài khoản đang ở chỗ khác.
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
