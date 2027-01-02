# MTMPage POC

POC kỹ thuật: tiếp nhận webhook đáng tin cậy, xử lý qua hàng đợi, ghi DB theo lô, hiển thị realtime, và gửi trả lời của nhân viên tới nền tảng.

**Chiều nhận:** webhook → hàng đợi Apalis trong PostgreSQL → worker ghi theo lô (kèm outbox, cùng transaction) → Redis Pub/Sub → WebSocket → giao diện Next.js.

- Không mất tin: webhook chỉ trả 200 sau khi job đã commit vào PostgreSQL.
- Không trùng tin: chống trùng hai lớp, ở hàng đợi và bằng unique key `(channel, external_message_id)` của `messages`.
- Hiện tin sớm (write-behind): tin hiện trên UI qua Redis trước khi ghi xong DB, rồi được thay bằng bản đã lưu. Redis chết thì tin vẫn hiện, chỉ chậm hơn (sau khi ghi DB).

**Chiều gửi (trả lời):** UI → API lưu tin trả lời + lịch gửi + event trong một transaction → worker gửi tới nền tảng (giả lập bằng `mtm-sim platform`) → trạng thái Đang gửi / Đã gửi / Gửi lỗi về UI qua outbox.

- Không mất tin: chính dòng `messages` là hàng đợi gửi; worker chết thì sau 30 s việc gửi được nhận lại.
- Không trùng: mã tin do client tạo (bấm 2 lần vẫn 1 tin); mỗi lần gửi mang cùng `Idempotency-Key`, nền tảng giữ một bản. Zalo không có khóa này: khi mất phản hồi, worker tra lịch sử chứ không gửi lại; không thấy thì hiện "Chưa rõ đã gửi" để nhân viên chọn. Lịch sử chỉ cho so được chữ: ảnh, file, sticker mất phản hồi luôn hiện "Chưa rõ đã gửi", vì ảnh shop gửi cùng lúc từ app Zalo (hay hộp thư của Page Facebook) trông giống hệt. Nhân viên xem trên nền tảng rồi bấm "Đã gửi" (phần còn lại của tin được gửi tiếp) hoặc "Gửi lại".
- Thử lại tự động khi nền tảng lỗi tạm thời (1, 2, 4 … 30 s, tối đa `OUTBOUND_MAX_ATTEMPTS` lần); lỗi 4xx thì đánh dấu lỗi ngay; nhân viên bấm "Thử lại" để gửi lại tin lỗi.
- Giữ thứ tự trong từng hội thoại: tin sau chỉ được gửi khi tin trước đã gửi xong hoặc đã lỗi hẳn.

**Ảnh (cả hai chiều):** JPEG, PNG, GIF, WebP, tối đa 10 MB mỗi ảnh, 10 ảnh mỗi tin. Tin của khách có hơn 10 ảnh, file thì vẫn được nhận: 9 cái đầu hiện như thường, cái thứ 10 hiện là "không hỗ trợ" để nhân viên biết khách gửi thêm; tất cả vẫn nằm trong `raw_payload`. Một ảnh, file không đọc được cũng chỉ riêng nó hiện là "không hỗ trợ".

- Nhận: webhook mang URL ảnh. Việc tải ảnh được ghi cùng transaction với tin, rồi worker chép ảnh về `MEDIA_DIR` (link của nền tảng thường hết hạn). Nền tảng lỗi tạm thời thì tải lại, tối đa khoảng 20 phút. Không tải được ảnh thì tin vẫn còn, UI báo "Không tải được ảnh".
- Gửi: UI tải ảnh lên API, rồi gửi tin kèm mã ảnh. Worker đẩy ảnh sang nền tảng trước, sau đó mới gửi tin. Ô soạn tin kiểm ảnh theo nền tảng của hội thoại ngay lúc chọn: Zalo chỉ JPG, PNG tới 1 MB; Messenger JPG, PNG, GIF tới 8 MB. Sticker là sticker Zalo, nên nút sticker tắt ở hội thoại Messenger. Tin nhắn nhanh có ảnh, file vượt luật của nền tảng thì bị chặn lúc bấm gửi.

**File (cả hai chiều):**

- Nhận: khách gửi loại file nào cũng được, tối đa 50 MB. Tải về giống ảnh. UI hiện tên, dung lượng và nút tải; file chỉ tải về, không bao giờ mở trên trang của ta. **Không quét virus.**
- Gửi: chỉ PDF, DOC, DOCX, CSV, tối đa 5 MB, đúng giới hạn của Zalo, cũng dùng cho Messenger. Nội dung phải khớp với đuôi file. Qua API Zalo, chữ và file là hai tin riêng, chữ đi trước.

**Tin thoại (chỉ chiều nhận):** Zalo gửi file AMR, trình duyệt không phát được, nên worker đổi sang MP3 bằng ffmpeg khi tải về. Không đổi được thì giữ file gốc để tải. Tối đa 5 MB. Zalo không cho OA gửi tin thoại.

**Trích dẫn (cả hai chiều):** bấm mũi tên cạnh một tin để trả lời đúng tin đó; bấm vào khối trích dẫn để tới tin gốc. Zalo chỉ cho trích dẫn kèm tin chữ, nên ảnh và file đi thành tin riêng ngay sau. Chỉ trích dẫn được tin khách đã lưu hoặc tin của ta đã gửi xong.

**Loại tin chưa hỗ trợ** (danh thiếp, loại Zalo thêm sau này): hiện "[Tin chưa hỗ trợ]" để nhân viên biết khách có nhắn. Dữ liệu gốc nằm ở cột `raw_payload`. GIF hiện như ảnh.

**Đã nhận, đã xem:** nền tảng báo qua webhook thì dòng dưới tin trả lời đổi từ "Đã gửi" sang "Đã nhận", "Đã xem". Zalo chỉ báo khi khách dùng **điện thoại**, nên không thấy "Đã xem" không có nghĩa là khách chưa xem. `start-all.ps1` bật sẵn phần giả lập: sau khi gửi 1 giây thì báo đã nhận, 4 giây thì báo đã xem.

**Tin chưa tới khách:** hội thoại có tin "Gửi lỗi" hoặc "Chưa rõ đã gửi" hiện nhãn đỏ trong danh sách; nút dấu chấm than ở thanh bên lọc riêng các hội thoại này. Nhãn mất khi gửi lại được, hoặc khi nhân viên bấm "Bỏ qua".

**Tìm kiếm:** tìm theo khách và trong toàn bộ nội dung tin, không cần gõ dấu; bấm vào kết quả thì tới đúng tin đó. Từ 3 ký tự trở lên mới tìm trong nội dung tin.

**Nhãn hội thoại:** bấm nhãn dưới khung chat, hoặc phím tắt, để gắn; bấm lần nữa để gỡ. Phím tắt một ký tự (1-9, A-Z) dùng Alt + phím đó; mã từ 2 đến 10 chữ hoặc số thì bấm Ctrl + Alt, gõ mã rồi Enter. Nút hình thẻ ở thanh bên mở khung "Lọc hội thoại theo nhãn": chọn nhãn (mỗi nhãn có số hội thoại đang mang nó), rồi chọn cách lọc: có 1 trong số các nhãn chọn, có đủ các nhãn đã chọn, hoặc chỉ chứa các nhãn đã chọn (không có nhãn nào khác); hoặc lọc hội thoại chưa gắn nhãn. Tạo nhãn ở **Cài đặt**: mỗi nhóm nhãn dùng cho các kênh được chọn, mỗi kênh dùng một nhóm. Tắt nhãn thì hội thoại cũ vẫn giữ nhãn; xóa nhãn thì hội thoại mất nhãn đó. Gắn, gỡ nhãn cần quyền "Gắn/gỡ nhãn hội thoại"; tạo, sửa nhãn cần quyền "Cài đặt nhãn hội thoại" (Cài đặt › Nhân viên › Phân quyền). Lịch sử gắn, gỡ (`GET /conversations/{id}/label-events`, chưa hiện trên giao diện) ghi tên người làm.

**Báo cáo nhãn hội thoại** (Báo cáo › Nhãn hội thoại): hai tab. "Nhãn hội thoại" đếm các nhãn đang gắn trên hội thoại, xếp vào ngày có tin nhắn cuối (của khách hay của shop); hội thoại có tin cuối ngoài khoảng ngày đã chọn thì không tính, nhãn đã xóa cũng không. "Lịch sử gắn gỡ nhãn" đếm từng lần gắn, gỡ theo ngày làm; cột Tổng ghi số lần gắn (xanh) và gỡ (đỏ); nhãn đã xóa vẫn còn, ghi "(đã xóa)". "Theo từng page" xem một page; "Theo doanh nghiệp" xem mọi page, lọc được theo nhóm nhãn. Mỗi lần xem tối đa 3 tháng. Biểu đồ tròn vẽ 10 nhãn dùng nhiều nhất, còn lại gộp vào "Khác"; bảng bên dưới có đủ mọi nhãn, lọc bằng "Chọn tags", xuất được file CSV. Cần quyền "Xem báo cáo nhãn hội thoại" (Cài đặt › Nhân viên › Phân quyền), bật sẵn cho nhóm Giám đốc.

**Báo cáo nhân viên** (Báo cáo › Nhân viên › Báo cáo nhân viên): hai tab, lọc theo page và khoảng ngày (tối đa 1 năm). "Tương tác theo nhân viên": Nhắn tin là số lượt nhân viên nhắn cho khách (mỗi hội thoại một ngày tính một lần); thời gian phản hồi trung bình tính từ tin đầu tiên khách chờ đến lúc nhân viên trả lời; khách mới là khách được tạo trong khoảng ngày (theo ngày tạo), còn lại là khách cũ; SĐT mang về là số điện thoại khách gửi lần đầu trong khoảng ngày. Tài khoản bị xóa thì số liệu cũ của người đó vẫn giữ, ghi "Nhân viên đã xóa", và tổng không đổi. Dòng Tổng đếm mỗi khách, mỗi số điện thoại một lần dù nhiều nhân viên cùng nhắn. "Chia hội thoại": số hội thoại được chia, đã xử lí (đã trả lời sau khi nhận), bị chuyển và tỉ lệ xử lí, theo nhân viên hoặc theo nhóm. Có biểu đồ cột theo nhân viên, biểu đồ tròn tỉ lệ, ẩn hiện cột và xuất CSV. Chưa có các cột Bình luận và Đơn hàng vì MTMPage chưa có bình luận, đơn hàng. Tab Tương tác cần quyền "Xem báo cáo nhân viên", bật sẵn cho nhóm Giám đốc; tab Chia hội thoại theo quyền xem số liệu chia hội thoại như cũ. Số liệu được cộng dồn ngay khi tin được ghi (trigger trong PostgreSQL, bảng `staff_report_daily` và các cột `last_message_direction`, `first_inbound_at` của hội thoại; migration `20261223000001_report_rollups`), nên báo cáo 1 năm không phải đọc lại mọi tin nhắn. Mỗi báo cáo chạy tối đa 30 giây; quá thời gian thì API trả 503 kèm lời nhắn chọn khoảng ngày ngắn hơn, để một báo cáo lớn không làm chậm inbox.

**Chọn các pages cần quản lý** (`/pages`): mỗi người chọn các page mình làm việc, như Vpage. Chưa chọn page nào thì sau khi đăng nhập app đưa thẳng tới màn này. Cột trái là nền tảng (Tất cả, Zalo OA, và Zalo cá nhân, Facebook khi có page), có ô tìm page, "Chọn tất cả" (cho các page đang hiện), phải chọn ít nhất một page rồi bấm "Truy cập" để vào. Hội thoại, báo cáo và socket realtime chỉ dùng các page đã chọn; các nhóm nhãn, tin nhắn nhanh vẫn gán được cho mọi page đã kết nối. Đổi lại ở menu tài khoản › "Chọn lại page". **Phân quyền page** (Cài đặt › Nhân viên, cột "Pages quản lý"; hay tích nhiều người rồi Thao tác › Gắn page / Gỡ page): mỗi người được giao tất cả các page (cả page kết nối sau này; tài khoản có từ trước giữ như vậy) hoặc chỉ một số page, ít nhất một. Giám đốc luôn có tất cả các page. Máy chủ chặn ở mọi yêu cầu (hội thoại, tin, báo cáo, socket): page không được giao trả 403, không chỉ bị ẩn; màn chọn page chỉ hiện các page được giao. Đổi có hiệu lực sau vài giây (bộ nhớ đệm phiên), không cần đăng nhập lại; page đã chọn mà không còn được giao thì tự rơi khỏi danh sách. Page đã kết nối hiện là các kênh trong `MOCK_CHANNELS` (tên là mã kênh); nút "Thêm kết nối" để sau, khi có kết nối Zalo OA, Zalo cá nhân, Facebook thật. Biến `NEXT_PUBLIC_CHANNELS` của web không còn dùng.

**Lịch sử đăng nhập/đăng xuất** (Cài đặt › Lịch sử đăng nhập/đăng xuất): mỗi lần đăng nhập, đăng xuất và đăng nhập không thành công (sai mật khẩu, sai tên đăng nhập, tài khoản bị khóa, ngoài giờ đăng nhập; các dòng này màu đỏ), mới nhất trước, 50 dòng mỗi trang. Mỗi dòng có tên hiển thị và tên đăng nhập của người làm, giờ (giờ Việt Nam), IP và trình duyệt (userAgent; trỏ chuột để xem đủ). Lọc theo loại log và khoảng ngày; "Xuất excel" tải file CSV gồm mọi dòng đang lọc. Lịch sử giữ 90 ngày, nên chỉ chọn được tối đa 90 ngày gần nhất. Đăng xuất chỉ ghi khi bấm Đăng xuất, không ghi khi phiên tự hết hạn. Với sai tên đăng nhập, cột Người thao tác hiện đúng chữ người đó đã gõ (có khi là mật khẩu gõ nhầm ô). Cần quyền "Xem lịch sử đăng nhập/đăng xuất", bật sẵn cho nhóm Giám đốc.

**Lịch hẹn (nhắc khách):** bấm "Tạo lịch hẹn" ở cột phải. Cần nhập nội dung; chọn thời gian, hoặc bấm "15 phút nữa", "30 phút nữa" hay "1 tiếng nữa"; chọn người nhận thông báo (mặc định là người tạo). Không đặt được thời gian trong quá khứ. Lịch có thể lặp lại hàng ngày, hàng tuần hoặc hàng tháng, kèm ngày kết thúc nếu muốn. Lịch hàng tháng đặt vào ngày 31 sẽ rơi vào ngày cuối của tháng ngắn hơn, rồi quay lại ngày 31. Người nhận thông báo thấy thẻ "Lịch nhắc hẹn – Bạn có N lịch nhắc hẹn" ở đầu danh sách hội thoại ngay khi lịch được tạo: N đếm mọi lịch chưa xong (chưa tới giờ hay đã quá giờ) mà họ được báo, cho tới khi lịch được hoàn thành hoặc hủy. Bấm vào thẻ để mở danh sách lịch hẹn. Hội thoại có lịch chưa xong hiện dấu ⏰ cùng nội dung lịch gần nhất ngay trên dòng của nó trong danh sách. Worker kiểm tra lịch đến giờ mỗi 5 giây (đổi bằng `APPOINTMENTS_EVERY_MS`). Một lịch lặp lại sẽ tạo lần kế tiếp khi lần này đến giờ; nếu worker dừng lâu, các lần đã lỡ không chạy bù. Lịch đã hủy thì dừng lặp, còn lịch hoàn thành sớm vẫn lặp tiếp. Nút Lịch hẹn ở thanh bên trái mở "Danh sách lịch hẹn" của mình (do mình tạo hoặc mình được báo), chia 5 tab như Vpage: Tất cả, Sắp diễn ra (trong 15 phút tới), Hoàn thành, Quá hạn, Đã hủy. Ai xem được hội thoại thì cũng xem, sửa, hoàn thành hoặc hủy được lịch của hội thoại đó.

**Ảnh / video / file / link:** mục này ở cột phải gom mọi ảnh, video, file và liên kết (kể cả liên kết gõ trong tin) của cả hội thoại, mới nhất trước. Bấm "Xem tất cả" để xem hết. Các phần khác của cột phải (ghim tin, đơn hàng) mới chỉ có giao diện.

**Thông tin khách hàng:** ô đầu tiên ở tab **Khách hàng** bên phải khung chat. Khi khách nhắn số điện thoại (di động 10 số, máy bàn 11 số bắt đầu bằng 02; viết liền, cách bằng dấu cách, dấu chấm, gạch ngang, hay bắt đầu bằng +84 đều được), số đó thành số chính của khách, kèm chữ "Tự nhận từ tin nhắn". Khách nhắn số mới hơn thì số mới thay số cũ. Số cũ vẫn nằm trong danh sách "Số khác khách đã gửi"; bấm "Đặt làm số chính" ở một số trong danh sách để dùng số đó. Email khách nhắn cũng được lấy theo cách này. Nếu nhân viên tự gõ hoặc chọn số thì số đó được giữ, số khách nhắn sau chỉ thêm vào danh sách. Muốn máy tự lấy số lại thì xóa trống ô số điện thoại. Bấm hình bút ở từng khung để sửa số điện thoại, email, địa chỉ. Tên khách sửa bằng hình bút cạnh tên ở đầu khung chat (Enter để lưu, Esc để hủy, để trống là quay về mã khách); tên đã đặt sẽ hiện thay mã khách trong danh sách, đầu khung chat, và trong từ khóa {FULL_NAME} của tin nhắn nhanh. Việc sửa cần quyền "Sửa thông tin khách hàng", bật sẵn cho mọi nhóm quyền. Hội thoại có số điện thoại hiện biểu tượng điện thoại xanh cạnh phong bì đã đọc/chưa đọc; nút hình điện thoại ở thanh bên lọc riêng các hội thoại này (dùng chung được với lọc theo nhãn và theo nhân viên). Ô tìm kiếm tìm được khách theo tên và theo số điện thoại; gõ từ 4 chữ số trở lên, có cách hay không đều được. Máy chỉ lấy số từ tin mới đến, không lấy từ tin đã có trước khi cập nhật.

**Ghim, tắt thông báo, tìm tin nhắn, chưa trả lời:** các nút dưới thông tin khách ở tab **Khách hàng**. "Ghim hội thoại" đưa hội thoại lên đầu danh sách, có hình ghim; mỗi người ghim riêng, tối đa 20 hội thoại. "Tắt thông báo" làm hội thoại không kêu và không tính vào bộ đếm chưa đọc của người tắt, có hình chuông gạch trong danh sách, đến khi bấm "Bật thông báo". "Tìm tin nhắn" mở ô tìm trong hội thoại đang mở (không cần gõ dấu); bấm một kết quả để nhảy tới tin đó trong khung chat. "Tạo lịch hẹn" chưa làm. Nút mũi tên trả lời ở thanh bên lọc các hội thoại có tin cuối là của khách ("Chưa trả lời"), dùng chung được với các bộ lọc khác.

**Ghi chú nội bộ:** ô ghi chú ở cột phải; Enter để lưu, Shift+Enter để xuống dòng. Chọn được màu nền, đính kèm ảnh và file PDF, DOC, DOCX, CSV. Khách không bao giờ nhận được ghi chú hay file trong ghi chú. Lưu lỗi thì nội dung vẫn còn trong ô.

**Tin nhắn nhanh:** gõ "/" rồi phím tắt trong ô chat (hoặc bấm nút tin nhắn ở thanh dưới ô chat để tìm), chọn bằng mũi tên và Enter hoặc Tab. Nội dung được chèn vào ô để sửa trước khi gửi; ảnh, file của tin nhắn đi kèm, và các tin nhắn con được gửi ngay sau, theo thứ tự (bấm hình bút để sửa hay bỏ chữ, ảnh của tin con cho riêng lần gửi đó). Tin không có phím tắt được gọi bằng "/" và số thứ tự của nó trong các tin đang bật (ví dụ /2); tắt việc này ở ô "Tắt tự động hiển thị phím tắt theo số thứ tự" của nhóm. Tạo và sửa ở **Cài đặt › Tin nhắn nhanh**: mỗi nhóm dùng cho các page được chọn, có nhập, xuất file Excel (chỉ chữ, không gồm ảnh, file). Từ khóa {FULL_NAME} được thay bằng tên khách, {STAFF_NAME} bằng tên hiển thị của nhân viên đang đăng nhập, {A|B} bằng một từ chọn ngẫu nhiên. "Ưu tiên gửi: chữ trước" gửi chữ thành tin riêng rồi mới tới ảnh, file. Ảnh, file của tin nhắn nhanh không bao giờ gửi thẳng: mỗi lần gửi, máy chủ tạo một bản sao cho hội thoại đó.

**Chia hội thoại** (ADR-028): bật ở **Cài đặt › Chia hội thoại**, tắt sẵn. Ba chế độ như Vpage: theo nhân viên (theo tỷ lệ, chỉ chia cho người đang online và đã bấm "Bắt đầu nhận hội thoại" ở thanh trên), theo nhóm, và thủ công (trưởng nhóm tự chia). Mỗi chế độ có nhiều cấu hình, một page chỉ nằm trong một cấu hình. Khi bật, nhân viên chỉ thấy hội thoại của mình; trưởng nhóm và nhóm quyền có "Xem tất cả hội thoại" thấy hết. Người phụ trách, chia lại và lịch sử chia ở tab **Chia hội thoại** bên phải khung chat; lọc theo người phụ trách bằng nút hình người ở thanh bên (khung "Lọc hội thoại được phân công": hội thoại chưa được phân công, và chọn nhiều nhân viên hoặc nhóm cùng lúc, bấm "Lọc" để áp dụng). Như Vpage, nhân viên chỉ thấy tên hiển thị và trạng thái online của người khác; tên đăng nhập và nhóm quyền chỉ hiện cho giám đốc, trưởng nhóm và người có quyền chia hội thoại, cài đặt chia hội thoại hoặc quản lý nhân viên (`GET /assignment/people`). Chia hội thoại theo **Phân quyền page**: hội thoại của một page chỉ được chia (tự động, chia tay, chuyển hay chia hàng loạt) cho người được giao page đó; người bị gỡ page mà đang giữ hội thoại có khách chờ thì hội thoại về lại danh sách chờ (lịch sử ghi "Người giữ bị gỡ page"), rồi chia cho người khác nếu có (hàm SQL `staff_on_page`, migration `20261223000006_staff_on_page`).

**Chia theo ca** (chế độ thứ 4, như Vpage): ở **Cài đặt › Chia hội thoại › Chia theo ca**, mỗi cấu hình có danh sách nhân viên (tối đa 50, tỷ lệ như Chia theo nhân viên) và các **ca làm việc**: tên ca, các ngày trong tuần, giờ bắt đầu - kết thúc, nhân viên trong ca. Hội thoại chỉ được chia cho người đang trong ca (và online nếu chọn). Hết ca, hội thoại vẫn ở lại với người đang giữ, trừ khi bật "Chuyển hội thoại cho nhân viên khác nếu… sau N phút" thì chuyển cho người đang trong ca. Ca qua nửa đêm thuộc ngày bắt đầu. Mỗi nhân viên có thể có ngày nghỉ (thêm so với Vpage).

**Tin nháp và âm báo:** chữ, ảnh, file đang soạn được giữ khi chuyển hội thoại. Tải lại trang hay mở lại trình duyệt thì chữ, trích dẫn, tin nhắn con và ảnh, file của tin nhắn nhanh vẫn còn (lưu trong trình duyệt, riêng từng nhân viên, xóa sau 7 ngày không đụng tới); ảnh, file chọn từ máy thì mất, phải chọn lại. Tin mới ở hội thoại khác có âm báo, bật tắt bằng nút chuông; tên tab hiện số hội thoại chưa đọc.

## Yêu cầu

Docker Desktop, Rust 1.100.1 (cố định trong `backend/rust-toolchain.toml`; rustup tự cài khi build), PowerShell hoặc bash. Máy chạy worker cần `ffmpeg` (`winget install Gyan.FFmpeg`) để nghe được tin thoại; thiếu thì mọi thứ khác vẫn chạy, tin thoại chỉ tải về được.

Phần dưới là chạy trên máy dev. Triển khai lên máy chủ bằng Docker (image cho API, worker, web; nginx https): xem [deploy/README.md](deploy/README.md).

## Chạy nhanh

```powershell
# 1. Docker (PG 55432, Redis 56379, MinIO 59000) + build release + migrate + chạy API, worker và nền tảng giả (3002) ở nền
.\scripts\start-all.ps1

# 2. Tạo tài khoản để đăng nhập (chạy trong backend/; mật khẩu 8-128 ký tự, gõ khi được hỏi)
cd backend; .\target\release\mtm-api.exe staff add lan "Trần Ngọc Lan"; cd ..

# 3. Giao diện, mở http://localhost:3000 và đăng nhập
pnpm install
pnpm web

# 4. Bắn tin giả rồi kiểm tra (chạy trong backend/)
cd backend
.\target\release\mtm-sim.exe send --run demo --count 200 --rate 20 --conversations 10
.\target\release\mtm-sim.exe verify --run demo

# 5. Trả lời: gõ trong ô nhập của hội thoại (Enter để gửi), hoặc bằng simulator
.\target\release\mtm-sim.exe reply --run demo --count 20 --demo
.\target\release\mtm-sim.exe verify-out --run demo
```

Đổi hành vi nền tảng giả ngay khi đang chạy (để thấy thử lại, sập, khôi phục):

```powershell
. .\scripts\lib.ps1
Set-Platform @{ failRate = 0.3 }        # 30 % yêu cầu lỗi 503
Set-Platform @{ down = $true }           # nền tảng sập: tin nằm "đang gửi"
Set-Platform @{ down = $false; failRate = 0 }
```

Tin trả lời có chứa `#reject` sẽ bị nền tảng giả từ chối (400) để xem trạng thái "Gửi lỗi".

| Script | Việc làm |
|---|---|
| `node scripts\get-stickers.mjs [--popular N]` | Tải hình các sticker nhân viên gửi được vào `apps/web/public/stickers` (không nằm trong git). `--popular N`: lấy lại danh sách N bộ phổ biến nhất của Zalo. `start-all` tự chạy lệnh này |
| `node scripts\get-store-maps.mjs` | Vẽ bản đồ nhỏ quanh từng cửa hàng trong `stores.json` vào `apps/web/public/stores` (nằm trong git), từ dữ liệu OpenStreetMap. Chỉ chạy lại khi cửa hàng thêm, dời hoặc đóng |
| `scripts\start-all.ps1 [-NoBuild]` | Bật Docker, build, migrate, tải hình sticker, chạy API, worker và nền tảng giả ở nền. Log ghi ở `backend\logs\` |
| `scripts\stop-all.ps1` | Tắt API, worker và nền tảng giả |
| `scripts\demo.ps1 start` | Chạy với dữ liệu demo trong DB riêng (`mtmpage_demo`), thay chỗ API và worker đang chạy. Có thêm `say`, `rush`, `worker-off`/`worker-on`, `platform-off`/`platform-on`, `stop`; cách dùng ở đầu file |
| `scripts\reset-db.ps1 -Yes` | Xóa toàn bộ dữ liệu test, giữ nguyên schema |
| `tests\run-all.ps1` | Chạy toàn bộ T01–T32. Xem [tests/README.md](tests/README.md) |
| `tests\load\bench-stages.ps1` | Đo độ trễ từng chặng và tải PG. Kết quả CSV ở `backend\runs\`. Các script đo khác xem [tests/README.md](tests/README.md) |

Muốn xem log trực tiếp thì không dùng `start-all`, mà chạy từng tiến trình trong terminal riêng: `.\target\release\mtm-api.exe serve` và `.\target\release\mtm-worker.exe`. Số đo độ trễ phải lấy từ bản `--release`; bản debug chậm hơn khoảng 30 lần.

## Đăng nhập

Mọi API và WebSocket đều cần đăng nhập (ADR-027), trừ webhook và `/health`. Chưa đăng nhập thì API trả 401 và giao diện chuyển về trang đăng nhập. Tài khoản tạm thời tạo bằng lệnh, sau này sẽ lấy từ ERP:

| Lệnh (trong `backend/`) | Việc |
|---|---|
| `mtm-api staff add <tên> "<Tên hiển thị>"` | Tạo tài khoản. Tên đăng nhập 3-50 ký tự `a-z 0-9 . - _`. Mật khẩu đọc từ `MTM_STAFF_PASSWORD` hoặc gõ vào khi được hỏi, không đặt trên dòng lệnh. Tài khoản mới là nhân viên thường (`agent`) |
| `mtm-api staff role <tên> director\|agent` | Đổi vai trò. `director` có mọi quyền, kể cả quản lý nhân viên và phân quyền: tài khoản đầu tiên cần lệnh này, các tài khoản sau tạo ở Cài đặt › Nhân viên |
| `mtm-api staff password <tên>` | Đổi mật khẩu; người đó bị đăng xuất ở mọi nơi |
| `mtm-api staff lock <tên>` / `unlock <tên>` | Khóa, mở khóa; khóa thì bị đăng xuất ngay, WebSocket đang mở bị đóng trong vòng 30 giây |
| `mtm-api staff list` | Danh sách, lần dùng gần nhất |

Phiên đăng nhập hết khi không dùng 12 giờ, và dài nhất 7 ngày. API nhớ phiên 5 giây để không hỏi DB ở mọi request, nên khóa hay đổi mật khẩu có hiệu lực chậm nhất sau 5 giây. Yêu cầu POST, PUT, DELETE từ trang của site khác bị từ chối (403). Sai mật khẩu 10 lần trong 15 phút thì tên đó bị chặn 15 phút ở địa chỉ IP đó; ở địa chỉ khác vẫn đăng nhập được (50 lần với một địa chỉ IP, mọi tên; 100 lần với một tên, mọi địa chỉ). Khi không biết địa chỉ (chưa đặt `TRUSTED_PROXIES`) thì chặn tên đó ở mọi nơi. Tên trong ghi chú, lịch sử nhãn và từ khóa {STAFF_NAME} là tên hiển thị của người đăng nhập. Demo có sẵn tài khoản `lan` và `minh`, mật khẩu `demo-2026`. Test và `mtm-sim` dùng tài khoản `tester` (tạo tự động, xem `Connect-Api` trong `scripts/lib.ps1`).

## Kết nối page

Mỗi page gửi tin qua adapter của nền tảng nó (ADR-030, `worker/src/channels/`). Worker chọn adapter theo page, đọc lại danh sách page mỗi 5 giây:

- page kết nối bằng lệnh dưới đây: gửi qua nền tảng của page, bằng token lưu trong DB;
- page của `MOCK_CHANNELS` có token trong `ZALO_ACCESS_TOKENS`: gửi qua Zalo OA;
- page khác của `MOCK_CHANNELS`: gửi qua nền tảng giả (`PLATFORM_URL`).

Page kết nối gửi được qua Zalo OA và Messenger (page Facebook).

Tin đến từ nền tảng qua webhook của nền tảng đó (`api/src/inbound/`). Webhook Zalo `POST /webhooks/zalo_oa` bật khi có `ZALO_APP_ID` và `ZALO_OA_SECRET_KEY`; nó nhận sự kiện của mọi page Zalo đã kết nối:

- tin của khách (chữ, ảnh, GIF, file, sticker, vị trí, link, âm thanh, video; loại khác hiện là "không hỗ trợ"), kể cả tin trả lời một tin khác. Zalo gửi lại một sự kiện thì vẫn chỉ có một tin;
- tin OA gửi: tin của MTMPage quay về (không hiện lần hai), và tin nhân viên gõ ở trang OA của Zalo, hiện như tin đã gửi không có người gửi;
- khách đã nhận, đã xem.

Webhook Messenger `/webhooks/facebook` bật khi có `FB_APP_ID`, `FB_APP_SECRET` và `FB_VERIFY_TOKEN`; nó nhận sự kiện của mọi page Facebook đã kết nối:

- `GET`: Meta kiểm tra webhook một lần khi cài ứng dụng, `hub.verify_token` phải đúng `FB_VERIFY_TOKEN`;
- tin của khách (chữ, ảnh, GIF, sticker, file, âm thanh, video, link, bài viết và reel chia sẻ; loại khác hiện là "không hỗ trợ"), kể cả tin trả lời một tin khác. Meta gom nhiều sự kiện vào một lần gọi: đọc theo thứ tự thời gian, gửi lại vẫn chỉ một tin;
- tin page gửi: tin của MTMPage quay về (không hiện lần hai), và tin nhân viên gõ ở hộp thư của Meta (Business Suite, ứng dụng Pages), hiện như tin đã gửi không có người gửi;
- đã nhận, đã xem: Meta báo "đã xem đến thời điểm T", nên mọi tin của ta gửi trước T được tính là đã xem;
- thả cảm xúc, sửa tin, nút bấm, chuyển hội thoại sang ứng dụng khác: trả 200, ghi log, chưa hiện.

Meta chỉ cho trả lời trong 24 giờ kể từ tin gần nhất của khách; sau đó tin báo "Gửi lỗi" kèm lý do. Một tin Messenger là chữ hoặc một tệp, nên tin trả lời đi thành chữ trước, rồi từng ảnh, từng file (ảnh JPG, PNG, GIF tới 8 MB, file tới 25 MB; không gửi được sticker Zalo). Mất phản hồi khi gửi thì worker tìm tin trong hội thoại (API Conversations) chứ không gửi lại. Tên khách chỉ có khi ứng dụng được Meta cấp Advanced Access cho hồ sơ người dùng.

Chữ ký sai thì 401. Sự kiện của page chưa kết nối, hay loại không dùng, được trả 200 rồi bỏ. Tên khách lấy từ nền tảng (worker hỏi mỗi khách một lần) khi khách chưa có tên; tên nhân viên đặt không bao giờ bị thay. `page list` cho biết lúc nhận sự kiện gần nhất của page.

| Lệnh (trong `backend/`) | Việc |
|---|---|
| `mtm-api page list` | Các page, nguồn (cấu hình hay kết nối), trạng thái, có token hay không. Không bao giờ in token |
| `mtm-api page connect <mã page> --platform zalo_oa\|facebook --external-id <mã OA hoặc mã page> [--name "<tên>"]` | Kết nối, hoặc kết nối lại với token mới. Access token đọc từ `MTM_PAGE_TOKEN`, refresh token từ `MTM_PAGE_REFRESH_TOKEN` (hoặc gõ vào 2 dòng khi được hỏi), mã hóa bằng `CHANNEL_SECRET_KEY` rồi mới lưu. Một page của `MOCK_CHANNELS` kết nối theo cách này thì chuyển thành page kết nối. Facebook: chỉ page token (không có refresh token); lệnh kiểm token đúng là của page đó rồi đăng ký page vào webhook của ứng dụng (`subscribed_apps`), lấy tên page nếu không có `--name` |
| `mtm-api page disconnect <mã page>` | Ngắt kết nối: xóa token, page không còn trong hộp thư, hội thoại cũ vẫn giữ |

Access token Zalo sống khoảng 25 giờ. Page kết nối kèm refresh token được worker gia hạn (cần `ZALO_APP_ID`, `ZALO_APP_SECRET`): ngay sau khi kết nối, rồi 1 giờ trước khi hết hạn. Mỗi refresh token chỉ dùng được một lần, nên mỗi lần gia hạn chỉ một worker làm. `page list` cho biết lần gia hạn tới. Không có refresh token thì page ngừng gửi được khi token hết hạn.

Page token Facebook không hết hạn, nhưng mất hiệu lực khi người cấp đổi mật khẩu hay gỡ ứng dụng.

Nền tảng không nhận token nữa (Zalo -216, -220; Meta 190) thì tin đang gửi báo "Gửi lỗi" ngay kèm lý do, page chuyển sang `token_invalid` (xem bằng `page list`) và được gia hạn ngay nếu có refresh token; gia hạn được thì page về `active`, bấm "Thử lại" ở tin đó. Zalo từ chối refresh token thì page giữ `token_invalid` kèm lý do: kết nối lại rồi bấm "Thử lại". Page có token trong `ZALO_ACCESS_TOKENS` tự về `active` khi gửi được tin.

## API

| Endpoint | Mô tả |
|---|---|
| `POST /auth/login` | Body `{"username","password"}`. 200 kèm cookie `mtm_session` (HttpOnly, SameSite=Lax); 401 sai tên hoặc mật khẩu (cùng một câu trả lời); 403 tài khoản bị khóa; 429 sai quá nhiều lần |
| `POST /auth/logout`, `GET /auth/me` | Đăng xuất (204); người đang đăng nhập `{"id","username","displayName"}` |
| `POST /webhooks/mock` | Nhận tin giả. 200 = đã vào hàng đợi bền (`duplicate: true` nếu trùng); 400 sai dữ liệu; 403 kênh ngoài phạm vi; 503 PG lỗi, gửi lại. Ảnh: `"attachments":[{"type":"image","url":"…"}]`, khi đó `content` được để trống. File: `{"type":"file","url":"…","name":"bao-gia.pdf","size":12345}` (`name`, `size` không bắt buộc) |
| `POST /webhooks/zalo_oa` | Sự kiện của Zalo OA (ADR-030), chữ ký `X-ZEvent-Signature`. 200 khi đã vào hàng đợi bền hoặc đã bỏ (page chưa kết nối, loại không dùng); 401 sai chữ ký; 503 PG lỗi. Tắt (404) khi thiếu `ZALO_APP_ID`, `ZALO_OA_SECRET_KEY` |
| `GET`, `POST /webhooks/facebook` | Sự kiện Messenger của page Facebook (ADR-030), chữ ký `X-Hub-Signature-256`. `GET`: Meta kiểm tra webhook (`hub.verify_token`, trả `hub.challenge`; sai thì 403). `POST`: như webhook Zalo; một sự kiện không đọc được thì bỏ, không trả lỗi, vì Meta lỗi nhiều sẽ ngừng gửi cho cả ứng dụng. Tắt (404) khi thiếu `FB_APP_ID`, `FB_APP_SECRET`, `FB_VERIFY_TOKEN` |
| `POST /webhooks/mock/receipts` | Khách đã nhận hoặc đã xem tin của ta. Body `{"platform":"mock","channelId","conversationId","event":"received"\|"seen","messageIds":[...],"at"}`, `messageIds` là mã tin của nền tảng. Ghi DB ngay, báo lại nhiều lần không sao; 503 thì gửi lại |
| `GET /conversations?channels=&before=&limit=&labels=&assignee=&phone=&unreplied=` | Danh sách hội thoại, mới nhất trước, phân trang bằng cursor (mặc định 50, tối đa 200 mỗi trang). Trang đầu có thêm hội thoại chưa ghi xong DB (id âm). `labels=1,2` kèm `match=any|all|only` (mặc định `any`), hoặc `labels=none`. `assignee=`: mã nhân viên, `me`, `team:<id>` và `none` (chưa được chia), cách nhau bằng dấu phẩy, khớp một trong số đó là được; `phone=1`: chỉ hội thoại có số điện thoại; `unreplied=1`: chỉ hội thoại có tin cuối là của khách; có lọc thì chỉ trả hội thoại đã ghi DB |
| `GET /conversations/label-counts?channels=` | Số hội thoại người đang đăng nhập thấy được trên mỗi nhãn `{"items":[{"labelId","count"}]}`, cho khung lọc theo nhãn |
| `GET /conversations/unread-count?channels=` | Số hội thoại có tin chưa đọc (gồm cả hội thoại chỉ đang có tin pending, trừ hội thoại người đang đăng nhập đã tắt thông báo), cho bộ đếm trên thanh trên cùng |
| `GET /conversations/{id}/messages?before=&limit=` | Lịch sử tin, phân trang bằng cursor |
| `POST /conversations/{id}/read` | Đánh dấu đã đọc |
| `POST /conversations/{id}/messages` | Trả lời. Body `{"clientMessageId","content","attachmentIds"?,"quoteMessageId"?}`; `quoteMessageId` là `id` của tin muốn trích dẫn, chỉ đi với tin chữ; `content` được để trống khi có ảnh hoặc file. 201 = đã lưu, đang gửi; 200 = mã tin này đã lưu trước đó (bấm 2 lần, client gửi lại); 409 = hội thoại chưa ghi xong DB, thử lại sau; 503 = gửi lại với cùng `clientMessageId` |
| `POST /conversations/{id}/media` | Tải ảnh lên để trả lời; body là nội dung file ảnh. 201 `{"id"}`, dùng cho **một** tin qua `attachmentIds`. 409 hội thoại chưa ghi xong DB; 413 quá 10 MB; 415 không phải JPEG/PNG/GIF/WebP (xét theo nội dung file, không theo tên). File: thêm `?type=file&name=bao-gia.pdf`; 413 quá 5 MB; 415 không phải PDF/DOC/DOCX/CSV hoặc nội dung không khớp đuôi file |
| `GET /media/{id}?channels=` | Nội dung ảnh hoặc file (file luôn ở dạng tải về). Dùng `HEAD` để chỉ hỏi trạng thái. 404 = chưa tải xong, thử lại sau; 410 = không tải được từ nền tảng |
| `POST /messages/{id}/retry` | Gửi lại một tin trả lời bị lỗi hoặc chưa rõ đã gửi ("Thử lại", "Gửi lại"). Bấm 2 lần không sao |
| `POST /messages/{id}/confirm-sent` | Đánh dấu đã gửi cho tin "chưa rõ đã gửi", khi nhân viên thấy tin trong Zalo. Bấm 2 lần không sao |
| `GET /conversations/marks?channels=` | Hội thoại người đang đăng nhập đã ghim (`pinned`, đủ như trong danh sách, ghim mới nhất trước) và đã tắt thông báo (`muted`: `{"id","channelId","externalConversationId"}`) |
| `GET /pages` | Các page đã kết nối và page người đang đăng nhập đã chọn: các page được giao, `{"pages":[{"id","platform","name","avatarUrl","selected"}]}`, `platform`: `zalo_oa`, `zalo_personal`, `facebook` |
| `PUT /pages/selection` | `{"channels":[...]}`: các page người đang đăng nhập làm việc từ giờ (ít nhất một, đều phải đã kết nối và được giao); 204, 400 kèm lý do |
| `GET /login-history?from=&to=&kind=&offset=&limit=` | Lịch sử đăng nhập/đăng xuất, mới nhất trước: `{"total","items":[{"id","result","username","displayName","ip","userAgent","at"}]}`. `from`, `to`: ngày giờ Việt Nam, tính cả hai đầu, mặc định hôm nay, tối đa 90 ngày gần nhất. `kind`: `login`, `logout`, `refused` (sai mật khẩu hoặc tên, bị khóa, ngoài giờ); bỏ trống là tất cả. `limit` mặc định 50, tối đa 20000. `result`: `ok`, `logout`, `wrong`, `locked`, `hours`. 403 khi không có quyền |
| `PUT /conversations/{id}/pin?channels=`, `DELETE /conversations/{id}/pin` | Ghim, bỏ ghim (204), riêng người đang đăng nhập. 409 khi đã ghim đủ 20 hội thoại, hoặc hội thoại chưa ghi xong DB; 404 không có hoặc ngoài phạm vi |
| `PUT /conversations/{id}/mute?channels=`, `DELETE /conversations/{id}/mute` | Tắt, bật lại thông báo (204), riêng người đang đăng nhập: không kêu, không tính vào bộ đếm chưa đọc |
| `GET /conversations/{id}/search?channels=&q=` | Tìm tin nhắn trong một hội thoại, không phân biệt dấu và hoa thường, mới nhất trước, tối đa 50: `{"items":[{"messageKey","content","sentAt",...}]}`. 404 ngoài phạm vi |
| `GET /conversations/{id}/customer` | Thông tin khách của hội thoại: `name`, `phone`, `phoneByStaff`, `email`, `emailByStaff`, `address`, `phones` (mọi số khách đã nhắn, mới nhất trước, tối đa 20) |
| `PUT /conversations/{id}/customer` | Lưu những trường gửi lên trong `{"name","phone","email","address"}`: trường không gửi giữ nguyên (số khách vừa nhắn lúc đang sửa không bị xóa), gửi `null` hoặc rỗng là xóa. Số khác số đang có thì tính là nhân viên nhập. Cần quyền "Sửa thông tin khách hàng". 400 sai dữ liệu (lý do trong `error`); 404 không có hoặc ngoài phạm vi; 409 hội thoại chưa ghi xong DB. Mọi màn hình nhận sự kiện `customer.updated` |
| `GET /ws?channels=` | WebSocket: `hello`, `message.pending`, `message.persisted`, `message.updated` (trạng thái gửi), `resync` |

## Công cụ mtm-sim

| Lệnh | Mô tả |
|---|---|
| `send --run X --count N --rate R [--conversations C] [--dup-each K] [--shuffle] [--demo] [--image-every K]` | Gửi webhook; ghi ID nhận 200 vào `runs/X/accepted.txt`. `--demo`: nội dung tin mẫu dễ đọc. `--image-every K`: cứ K tin có một tin kèm ảnh (một nửa không có chữ) |
| `listen --run X [--seconds S] [--expect N] [--disconnect-after N]` | Client WebSocket giống UI: upsert theo key, pending không bao giờ đè persisted, resync qua REST. Ghi `runs/X/ws.csv` |
| `verify --run X [--reads]` | Chờ hàng đợi rỗng, so tập ID với DB, kiểm tra outbox, unread, tin cuối, DLQ. Độ trễ lưu tính đến lúc COMMIT thật. `--reads`: trong lúc chạy có người đánh dấu đã đọc, nên chỉ yêu cầu unread không vượt số tin |
| `stages --run X` | Tách độ trễ theo chặng: enqueue → chờ hàng đợi → chờ gom lô → ghi DB → outbox → WebSocket |
| `platform [--fail-rate P] [--lost-response-rate P] [--latency-ms N] [--receipts-url URL]` | Nền tảng giả nhận tin trả lời (cổng 3002). Chống trùng theo `Idempotency-Key`. `GET /deliveries` xem khách đã nhận gì; `GET /images/{tên}`, `GET /files/{tên}`, `GET /videos/{tên}`, `GET /voices/{tên}` và `GET /api/emoticon/oasticker?eid={mã}` là ảnh, file, video, tin thoại và sticker khách gửi; `POST /media` nhận ảnh và file của nhân viên; `POST /admin/config` đổi hành vi. Kèm bộ giả lập Messenger (Graph API: gửi tin, Conversations, hồ sơ khách, `subscribed_apps`, `debug_token`), webhook ký như Meta, page `fb-page-001..003` với token `pt-<page>-1`, `--messenger-webhook URL`; `/admin/messenger/*` để khách nhắn, gửi lại sự kiện, báo đã xem, đổi token |
| `reply --run X --count N [--tag T] [--dup-each K] [--reject-every N] [--demo]` | Gửi tin trả lời qua API như UI, vào các hội thoại của run X; lỗi mạng/503 thì gửi lại cùng mã tin |
| `verify-out --run X [--tag T] [--expect-failed N]` | Chờ gửi xong, đối chiếu DB với nền tảng: đủ tin, mỗi khách nhận đúng 1 lần, đúng thứ tự từng hội thoại |

Log mặc định là JSON, mỗi dòng một sự kiện. Muốn log dễ đọc khi dev thì đặt `$env:LOG_FORMAT="pretty"`. Mức log đặt qua `RUST_LOG`, ví dụ `RUST_LOG=debug`.

## Test

```powershell
cd backend
cargo test --workspace                       # unit test, không cần Docker
cargo test --workspace -- --include-ignored  # thêm integration test, cần docker compose up
cd ..
```

Integration test không đụng dữ liệu của app:
- Test database chạy trên database riêng `mtmpage_test`. Database này tự tạo và tự migrate; đổi bằng `TEST_DATABASE_URL`, nhưng tên phải kết thúc bằng `_test`.
- Test S3 ghi vào bucket `mtm-test` của MinIO local; đổi bằng `S3_TEST_*`.

Test của web:

```powershell
pnpm --filter mtm-web test                   # test của web app (node --test), vd. trang đăng nhập chỉ quay về trang của mình
```

Test end-to-end, test sự cố và đo hiệu năng nằm trong [tests/](tests/README.md). Tải hỗn hợp (webhook + 100 nhân viên dùng inbox + WebSocket, có ngưỡng p95) chạy bằng k6: `.\tests\k6\run-mixed.ps1`.

### Kiểm tra SQL lúc build

Mọi câu SQL viết bằng macro `sqlx::query!` / `query_as!` / `query_scalar!`. Lúc build, macro đối chiếu câu SQL với schema: sai tên cột, thiếu tham số, sai kiểu hoặc quên `Option` cho cột có thể NULL đều thành lỗi build.

- Build bình thường **không cần PostgreSQL**: `backend/.cargo/config.toml` đặt `SQLX_OFFLINE=true`, nên macro đọc schema đã lưu trong `backend/.sqlx/` (thư mục này được commit).
- Sau khi **sửa hoặc thêm câu SQL, hoặc thêm migration**, phải cập nhật lại `.sqlx/` rồi commit cùng code. Luôn tạo từ **một database trống chỉ có migration** (`mtmpage_sqlx`), không dùng DB đang có dữ liệu test: sqlx suy luận cột nào có thể NULL theo query plan, mà plan đổi theo lượng dữ liệu, nên tạo từ DB có dữ liệu thì cache lệch chập chờn.

```powershell
cargo install sqlx-cli --version =0.9.1 --locked --no-default-features --features postgres,rustls  # một lần
cd backend
docker exec mtmpage_poc_pg createdb -U poc mtmpage_sqlx                       # một lần
$env:DATABASE_URL = "postgres://poc:poc@127.0.0.1:55432/mtmpage_sqlx"
.\target\release\mtm-api.exe migrate                       # áp dụng migration mới vào DB trống
cargo sqlx prepare --workspace -- --all-targets           # ghi lại .sqlx/
cargo sqlx prepare --workspace --check -- --all-targets   # kiểm tra .sqlx/ còn khớp code (dùng cho CI)
Remove-Item env:DATABASE_URL                              # tránh để các lệnh sau trỏ nhầm vào DB trống
```

- Nếu quên bước này, build báo `no cached data for this query`.
- Cột có thể NULL thì Rust nhận `Option<T>`. Với cột biểu thức (`count(*)`, `EXISTS`, subquery…), sqlx không biết nó có NULL hay không, nên đặt tên dạng `AS "ten!"` để ép thành không NULL. Với LEFT JOIN, ép tường minh cả hai phía: `"ten!"` cho cột luôn có giá trị, `"ten?"` cho cột có thể NULL.

## Cấu hình

Đọc từ biến môi trường hoặc file `.env`. Mẫu ở [.env.example](.env.example), giá trị mặc định ở [config.rs](backend/crates/common/src/config.rs).

| Biến | Mặc định | Ý nghĩa |
|---|---|---|
| `APP_ENV` | `development` | `production`: API và worker không khởi động khi cấu hình chưa an toàn (`COOKIE_SECURE` chưa bật, `WEB_ORIGINS` trống hoặc không phải https, `DATABASE_URL` hay khóa S3 còn là giá trị thử, webhook giả còn bật). Lỗi liệt kê hết những gì cần sửa |
| `MOCK_WEBHOOKS` | `true` (`false` khi `production`) | Bật `/webhooks/mock` và `/webhooks/mock/receipts`. Hai route này **không có chữ ký**: ai gọi được API là giả được tin của khách. `production` không cho bật |
| `DATABASE_URL` | `postgres://poc:poc@127.0.0.1:55432/mtmpage` | |
| `DATABASE_PASSWORD` | (trống) | Mật khẩu PostgreSQL để riêng, thay mật khẩu trong `DATABASE_URL`. Mật khẩu có ký tự gì cũng được, còn trong URL thì `/`, `@`, `:` làm hỏng URL. Bản prod dùng cách này |
| `REDIS_URL` | `redis://127.0.0.1:56379` | |
| `REDIS_PASSWORD` | (trống) | Như `DATABASE_PASSWORD`, cho `REDIS_URL` |
| `API_BIND` | `127.0.0.1:3001` | |
| `MOCK_CHANNELS` | `oa-test-001,oa-test-002,oa-test-003` | Các page từ cấu hình. Page kết nối từ app (ADR-030) nằm trong bảng `pages`, không cần liệt kê ở đây. API đọc lại danh sách page mỗi 5 giây. Xem các page và trạng thái: `mtm-api page list`; kết nối page: `mtm-api page connect` (xem [Kết nối page](#kết-nối-page)) |
| `COOKIE_SECURE` | `false` | `true` khi giao diện chạy qua https: cookie đăng nhập chỉ đi qua https |
| `TRUSTED_PROXIES` | (trống) | Địa chỉ IP các proxy được tin header X-Forwarded-For, để giới hạn đăng nhập theo IP đúng người. Trống = không tin ai, dùng IP của kết nối. Chỉ đặt cho proxy tự nối IP nó thấy (nginx với `$proxy_add_x_forwarded_for`); Next một mình thì không, vì nó chuyển nguyên header trình duyệt gửi |
| `FAULT_SLEEP_AFTER_COMMIT_MS` | (trống) | **Chỉ để test T03**: worker ngủ sau commit, trước ack |
| `PG_MAX_CONNECTIONS` | `20` | Số kết nối PG của mỗi tiến trình (API, worker) |
| `PG_INGEST_CONNECTIONS` | `10` | Chỉ ở API: pool riêng cho webhook enqueue, để request đọc chậm không làm webhook hết kết nối |
| `PG_ACQUIRE_TIMEOUT_MS` | `1000` | Thời gian chờ lấy kết nối PG. Ngắn để PG chết thì trả 503 nhanh |
| `QUEUE_HEARTBEAT_SECS` × `QUEUE_MISSED_HEARTBEATS` | 2 × 5 | = 10 s, sau thời gian này job của worker chết được thu hồi |
| `QUEUE_MAX_ATTEMPTS` | `10` | Số lần thử tối đa. Crash cũng bị tính |
| `QUEUE_WAKEUP` | `redis` | Cách báo worker có job mới. `redis`: API `PUBLISH` sau khi enqueue, trigger NOTIFY của Apalis bị tắt (bỏ khóa toàn cục lúc commit, xem ADR-005). `notify`: trigger của Apalis như cũ. Đặt cho **cả API và worker**; API tự bật/tắt trigger khi khởi động |
| `JOBS_RETENTION_SECS` | `172800` (2 ngày) | Worker xóa job **Done** cũ hơn mức này (Apalis không tự xóa). Không đụng job Pending/Running/Failed. Nên dài hơn thời gian các kênh còn gửi lại webhook; webhook gửi lại sau mốc này được nhận thành job mới và bị khóa unique của `messages` chặn trùng (T15) |
| `JOBS_CLEANUP_INTERVAL_SECS` | `3600` | Chu kỳ dọn; `0` = tắt |
| `JOBS_CLEANUP_BATCH` | `5000` | Số dòng mỗi lần xóa (transaction ngắn) |
| `OUTBOX_RETENTION_SECS` | `86400` (1 ngày) | Cùng lượt dọn, worker xóa event outbox **đã publish** cũ hơn mức này (ADR-008). Không có gì đọc lại event đã publish (UI bắt kịp từ `messages`), nên chỉ giữ để tra cứu sự cố. Event chưa publish không bao giờ bị xóa. `0` = giữ mãi |
| `QUEUE_POLL_MS` | `200` | Worker vẫn lấy job ít nhất mỗi khoảng này khi không được đánh thức (mất tín hiệu, Redis chết) |
| `WORKER_CONCURRENCY` | `100` | Số job xử lý đồng thời trong 1 worker. Không được lớn hơn `QUEUE_FETCH_BATCH`, nếu không worker Apalis có thể treo |
| `BATCH_SIZE` / `FLUSH_INTERVAL_MS` / `BATCH_MAX_BYTES` | 100 / 200 / 1 MiB | Một lô được ghi khi đạt giới hạn nào trước. `FLUSH_INTERVAL_MS=0` = flush thích ứng (ghi ngay khi không còn tin chờ) |
| `PLATFORM_URL` | `http://127.0.0.1:3002` | Nơi worker gửi tin trả lời (`POST /send`). Mặc định là nền tảng giả `mtm-sim platform` |
| `PLATFORM_TIMEOUT_MS` | `5000` | Thời gian chờ một lần gửi, gồm cả đẩy ảnh. Tối đa 20000, vì sau 30 s việc gửi bị coi là bỏ dở và được nhận lại |
| `OUTBOUND_MAX_ATTEMPTS` | `10` | Số lần gửi khi nền tảng lỗi tạm thời (5xx, 408, 429, timeout), cách nhau 1, 2, 4 … 30 s (tổng khoảng 3 phút). Hết lượt thì tin thành "Gửi lỗi". Lỗi 4xx khác: lỗi ngay, không thử lại |
| `OUTBOUND_BATCH` | `64` | Số tin trả lời gửi song song mỗi lượt (mỗi hội thoại tối đa 1 tin, để giữ thứ tự) |
| `OUTBOUND_POLL_MS` | `200` | Worker tìm tin cần gửi ít nhất mỗi khoảng này (API còn đánh thức qua Redis ngay khi có tin) |
| `ZALO_ACCESS_TOKENS` | (trống) | `kênh=token,kênh=token`. Kênh có token thì gửi qua API Zalo OA, kênh khác vẫn gửi qua `PLATFORM_URL`. Không ghi ra log. Page kết nối bằng `mtm-api page connect` dùng token lưu trong DB, không cần ở đây |
| `ZALO_API_URL` | `http://127.0.0.1:3002` | Mặc định là API kiểu Zalo của nền tảng giả |
| `CHANNEL_SECRET_KEY` | (trống) | Khóa mã hóa token của page kết nối từ app (ADR-030): 32 byte ngẫu nhiên dạng base64 (`openssl rand -base64 32`), giống nhau ở API và worker. Không ghi ra log. Mất hoặc đổi khóa thì token đã lưu không mở được nữa, phải kết nối lại mọi page: giữ một bản ngoài máy chủ cùng bản sao lưu |
| `ZALO_APP_ID` / `ZALO_OA_SECRET_KEY` | (trống) | Mã ứng dụng Zalo và "OA secret key" của nó, để kiểm chữ ký webhook Zalo. Đặt cả hai thì có `POST /webhooks/zalo_oa`, không thì không. Khóa không ghi ra log |
| `ZALO_APP_SECRET` | (trống) | "App Secret Key" của ứng dụng Zalo, đi cùng `ZALO_APP_ID`: worker gia hạn token của page kết nối. Không ghi ra log |
| `ZALO_OAUTH_URL` | `http://127.0.0.1:3002` | Nơi Zalo gia hạn token (`https://oauth.zaloapp.com` khi chạy thật). Mặc định là nền tảng giả |
| `ZALO_RATE_PER_MINUTE` | `100` | Số lượt gọi Zalo mỗi phút của một OA, tính riêng trong từng worker |
| `FB_APP_ID` / `FB_APP_SECRET` / `FB_VERIFY_TOKEN` | (trống) | Ứng dụng Meta của các page Facebook: mã, "App Secret" (Meta ký webhook bằng nó) và chuỗi tự chọn nhập ở mục Webhooks khi cài. Đặt đủ cả ba thì có `/webhooks/facebook`, thiếu một cái thì không chạy. Khóa và chuỗi không ghi ra log |
| `FB_GRAPH_URL` | `http://127.0.0.1:3002` | Graph API (`https://graph.facebook.com` khi chạy thật). Mặc định là bộ giả lập Messenger của nền tảng giả |
| `FB_GRAPH_VERSION` | `v27.0` | Phiên bản Graph API; Meta giữ mỗi phiên bản khoảng hai năm |
| `MEDIA_STORE` | `local` | Nơi lưu ảnh và file (ADR-029): `local` (thư mục `MEDIA_DIR`) hoặc `s3` (bucket riêng tư, xem các biến `S3_*`). Kiểm tra bằng `mtm-api media check`; chép file đang có trên ổ lên bucket bằng `mtm-api media upload-local` (chạy lại được) |
| `MEDIA_DIR` | `media` | Thư mục chứa ảnh, sticker và file (tính từ thư mục chạy, tức `backend/media`). API và worker phải dùng **cùng một** thư mục |
| `S3_ENDPOINT` | (trống) | Trống = AWS. Máy local: `http://127.0.0.1:59000` (MinIO của docker compose). Dùng được R2 và các dịch vụ trong nước có API S3 |
| `S3_REGION` | `us-east-1` | |
| `S3_BUCKET`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY` | (bắt buộc với `s3`) | Máy local: `mtm-media`, `mtm-local`, `mtm-local-secret`. Khóa bí mật không bao giờ được in ra log |
| `S3_PREFIX` | (trống) | Thêm trước tên mọi file, ví dụ `media/`, khi dùng chung bucket |
| `S3_VIRTUAL_HOSTED` | tự chọn | `false` (path style) khi có `S3_ENDPOINT`, `true` với AWS |
| `MEDIA_ALLOWED_HOSTS` | `127.0.0.1:3002` | Các `host`, `host:cổng` hoặc `*.tên-miền` (mọi host dưới tên miền đó, cổng mặc định) mà worker được phép tải ảnh, sticker và file về. Messenger: `*.fbcdn.net,lookaside.fbsbx.com`. URL nằm trong webhook nên không được gọi tùy ý vào mạng nội bộ |
| `FFMPEG` | `ffmpeg` | Chương trình đổi tin thoại sang MP3: tên (tìm trong `PATH`) hoặc đường dẫn đầy đủ. Không chạy được thì worker ghi cảnh báo `media.no_ffmpeg` khi khởi động |
| `FAULT_SLEEP_AFTER_SEND_MS` | (trống) | **Chỉ để test T19**: worker ngủ sau khi nền tảng nhận tin, trước khi ghi "đã gửi" |

## Cấu trúc

```text
POC-MTPAGE/
├── apps/web/                   # Next.js 16 + TanStack Query + Tailwind 4
│   └── src/
│       ├── app/                # route, layout, providers
│       ├── components/inbox/   # TopNav, SideBar, ConversationList, ChatPanel, CustomerPanel
│       └── lib/                # api (REST + kiểu dữ liệu), realtime (WS), replies (gửi trả lời), queries, format, utils
├── backend/
│   ├── Cargo.toml              # Cargo workspace, pin phiên bản dùng chung
│   ├── .cargo/config.toml      # SQLX_OFFLINE=true: build không cần PG
│   ├── .sqlx/                  # Schema của từng câu SQL, do `cargo sqlx prepare` tạo (xem "Kiểm tra SQL lúc build")
│   ├── migrations/             # Schema nghiệp vụ (sqlx migrate)
│   ├── crates/
│   │   ├── api/                # binary mtm-api: webhook, REST, trả lời, WebSocket, health
│   │   ├── worker/             # binary mtm-worker: handler ingest, outbox dispatcher, sender (gửi trả lời), supervisor
│   │   ├── domain/             # quy tắc nghiệp vụ không IO (validate tin đến, tin trả lời)
│   │   ├── contracts/          # DTO, envelope, event (không IO)
│   │   ├── database/           # pool PG, ghi tin, đọc hội thoại, outbox, tin trả lời (outbound)
│   │   ├── media/              # kho ảnh và file trên đĩa, nhận dạng loại theo nội dung
│   │   ├── queue/              # apalis-postgres + các quy tắc ADR-001
│   │   ├── realtime/           # Redis Pub/Sub: publisher (worker), subscriber và hub (api)
│   │   └── common/             # config, logging
│   └── tools/sim/              # binary mtm-sim: bắn tải, nghe WS, verify, nền tảng giả, gửi trả lời
├── tests/
│   ├── load/                   # T01, T07, các script đo hiệu năng
│   └── failure/                # T02, T03, T04, T11, T12-T14 (đọc ghép pending, Redis lỗi), T15-T17, T18-T20 (trả lời), T22 (ảnh, sticker), T23 (trả lời qua API kiểu Zalo), T24 (file), T25 (vị trí), T26 (liên kết), T27 (video), T28 (tin thoại), T29 (trích dẫn), T30 (đã nhận, đã xem), T31 (tin chưa hỗ trợ), T32 (nhãn), T33 (ghi chú), T34 (tin nhắn nhanh), T35 (đăng nhập, nhân viên, phân quyền), T36 (chia hội thoại), T37-T39 (Zalo: page kết nối, webhook, gia hạn token), T40 (Messenger)
├── scripts/                    # start-all, stop-all, reset-db, get-stickers (tải hình sticker của Zalo), get-store-maps (vẽ bản đồ cửa hàng)
├── spikes/apalis-pg/           # spike M0, giữ lại làm bằng chứng
├── docker-compose.yml
├── pnpm-workspace.yaml
└── README.md
```
