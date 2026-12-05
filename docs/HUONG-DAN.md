# Hướng dẫn sử dụng Browser Fingerprint

Browser Fingerprint quản lý nhiều **hồ sơ trình duyệt** tách biệt trên một máy. Mỗi hồ sơ là một trình duyệt Chromium riêng với:

- **dấu vân tay riêng** (canvas, WebGL, âm thanh, phần cứng…), cố định cho hồ sơ đó;
- **proxy riêng**, nên mỗi hồ sơ ra Internet bằng một IP khác;
- **cookie, phiên đăng nhập, extension riêng**, không lẫn sang hồ sơ khác.

Đăng nhập một lần thì lần sau mở hồ sơ vẫn còn đăng nhập.

![Màn hình chính](huong-dan/01-ho-so.png)

## Mục lục

1. [Cài đặt và lần mở đầu tiên](#1-cài-đặt-và-lần-mở-đầu-tiên)
2. [Làm quen với giao diện](#2-làm-quen-với-giao-diện)
3. [Thêm proxy](#3-thêm-proxy)
4. [Tạo hồ sơ](#4-tạo-hồ-sơ)
5. [Khởi động và dừng hồ sơ](#5-khởi-động-và-dừng-hồ-sơ)
6. [Làm việc với nhiều hồ sơ một lúc](#6-làm-việc-với-nhiều-hồ-sơ-một-lúc)
7. [Nhóm](#7-nhóm)
8. [Nhập và xuất cookie](#8-nhập-và-xuất-cookie)
9. [Extension (ví crypto và các extension khác)](#9-extension-ví-crypto-và-các-extension-khác)
10. [Tự giải captcha bằng CapMonster](#10-tự-giải-captcha-bằng-capmonster)
11. [Tự động hoá: Playwright, lệnh bf, trợ lý AI](#11-tự-động-hoá-playwright-lệnh-bf-trợ-lý-ai)
12. [Mẹo để không bị lộ](#12-mẹo-để-không-bị-lộ)
13. [Dữ liệu nằm ở đâu, sao lưu thế nào](#13-dữ-liệu-nằm-ở-đâu-sao-lưu-thế-nào)
14. [Câu hỏi thường gặp](#14-câu-hỏi-thường-gặp)
15. [Nâng cấp từ 1.x lên 2.0](#15-nâng-cấp-từ-1x-lên-20)
16. [Chạy trên server Linux](#16-chạy-trên-server-linux)

---

## 1. Cài đặt và lần mở đầu tiên

**macOS (chỉ Mac chip Apple: M1, M2, M3, M4…).** Mở file `Browser Fingerprint_2.0.0_aarch64.dmg` và kéo app vào thư mục Applications. Bộ cài khoảng 9 MB.

- App không có chữ ký số của Apple. File dmg bạn tự build trên máy mình thì mở được ngay.
- Nếu chép sang máy khác, lần đầu macOS sẽ chặn. Bấm chuột phải vào app > **Mở** > **Mở**, hoặc vào **Cài đặt hệ thống > Quyền riêng tư và bảo mật** và bấm **Vẫn mở**.
- Đang dùng bản 1.x? Xem [mục 15](#15-nâng-cấp-từ-1x-lên-20): kéo đè lên app cũ, dữ liệu giữ nguyên.

**Windows.** Chạy `Browser-Fingerprint-2.0.0-x64-setup.exe` (Windows 10/11 64-bit). Bộ cài cài cho tài khoản Windows hiện tại (không cần quyền quản trị) và tạo lối tắt. Đang dùng bản 1.x? Xem [mục 15](#15-nâng-cấp-từ-1x-lên-20) trước khi cài.

- SmartScreen sẽ cảnh báo vì không có chữ ký số: bấm **Thông tin thêm** > **Vẫn chạy**.
- Bản Windows 2.0 đã qua test tự động trên Windows nhưng chưa được chạy thử trên máy Windows thật. Nếu gặp lỗi, ghi lại thông báo lỗi; bản 1.0.1 vẫn tải được nếu cần quay lại.

**Lần mở đầu tiên**, app cần tải **nhân trình duyệt**: bản Chromium đã vá dấu vân tay, khoảng 140–190 MB. Bấm **Tải và cài nhân** và chờ thanh tiến trình chạy hết. File được tải từ GitHub và kiểm tra SHA-256 trước khi cài. Chỉ cần làm một lần.

## 2. Làm quen với giao diện

Thanh bên trái có năm trang:

| Trang | Dùng để |
|---|---|
| **Hồ sơ** | Xem, tạo, sửa, khởi động, dừng hồ sơ. Số màu xanh bên cạnh là số hồ sơ đang chạy. |
| **Proxy** | Thêm proxy, kiểm tra proxy còn sống không và ra IP, quốc gia nào. |
| **Nhóm** | Chia hồ sơ theo việc: Instagram, Facebook, Airdrop… |
| **Extension** | Thư viện extension dùng chung, gán cho hồ sơ hoặc cả nhóm. |
| **Cài đặt** | Phiên bản nhân, trạng thái API cục bộ, file token. |

Góc dưới thanh bên cho biết API cục bộ có đang chạy không và phiên bản nhân.

Giao diện sáng hay tối tự theo cài đặt của máy.

![Nền tối](huong-dan/13-nen-toi.png)

## 3. Thêm proxy

Nên thêm proxy trước rồi mới tạo hồ sơ. Vào trang **Proxy** > **Thêm proxy**.

**Thêm từng proxy**, tab **Một proxy**: chọn giao thức (HTTP hoặc SOCKS5), nhập địa chỉ, cổng, và tài khoản, mật khẩu nếu có.

![Thêm một proxy](huong-dan/08-them-proxy.png)

**Thêm cả danh sách**, tab **Dán danh sách**: dán mỗi dòng một proxy. App nhận các dạng:

```
socks5://user:pass@1.2.3.4:1080
user:pass@5.6.7.8:8080
5.6.7.8:8080:user:pass
9.9.9.9:3128
```

- Dòng không ghi giao thức dùng giao thức chọn ở ô bên dưới.
- Dòng trống, dòng bắt đầu bằng `#`, và proxy đã có sẵn đều bị bỏ qua.
- Dòng sai được báo theo số dòng để bạn sửa; các dòng đúng vẫn được thêm.
- Dòng hiểu được theo hai cách (ví dụ mật khẩu có ký tự `@`) bị từ chối thay vì đoán. Khi đó hãy viết lại dòng đó ở dạng `giao_thức://user:pass@host:port`.

![Dán danh sách proxy](huong-dan/09-dan-danh-sach.png)

**Kiểm tra proxy.** Bấm nút ↻ trên từng dòng, hoặc **Kiểm tra tất cả**. Proxy sống hiện chấm xanh kèm IP, quốc gia, múi giờ; proxy chết hiện chấm đỏ kèm lý do.

![Danh sách proxy](huong-dan/07-proxy.png)

- Kiểm tra gửi đúng một request tới dịch vụ tra IP (ip-api.com) **qua chính proxy đó**.
- Dịch vụ này giới hạn khoảng 45 lần mỗi phút. Với danh sách vài chục proxy, một số dòng có thể báo "giới hạn tốc độ": chờ một phút rồi kiểm tra lại những dòng đó.
- Mật khẩu proxy được mã hoá bằng kho khoá của hệ điều hành (Keychain trên Mac) và không bao giờ hiện lại trên giao diện.

## 4. Tạo hồ sơ

Trang **Hồ sơ** > **Hồ sơ mới**. Bảng bên phải gồm ba phần.

![Tạo hồ sơ mới](huong-dan/02-ho-so-moi.png)

**Cơ bản**
- **Tên:** đặt sao cho dễ nhận ra, ví dụ `IG-US-01`.
- **Nhóm:** không bắt buộc.
- **Ghi chú:** tài khoản, việc cần làm… Dòng đầu của ghi chú hiện dưới tên hồ sơ trong danh sách.

**Mạng**
- **Proxy:** chọn trong danh sách proxy đã thêm. Chọn "Không dùng" thì hồ sơ đi thẳng bằng IP thật của bạn.
- **Múi giờ:** nên khớp với vùng của proxy. Nếu proxy đã kiểm tra thành công, app hiện nút **Dùng múi giờ của proxy** để điền đúng chỉ bằng một cú bấm.
- **Ngôn ngữ** và **Accept-Language:** nên khớp với quốc gia của proxy, ví dụ proxy Mỹ thì `en-US` và `en-US,en`.

**Dấu vân tay**
- **Hệ điều hành giả:** để mặc định là hệ điều hành thật của máy. Giả hệ điều hành khác dễ lộ qua font và card đồ hoạ; app cảnh báo nếu bạn đổi.
- **Số nhân CPU:** bỏ trống để nhân trình duyệt tự chọn.
- **Màn hình:** chọn một độ phân giải phổ biến cho hệ điều hành giả, hoặc **Tự nhập…** (rộng, cao, tỉ lệ điểm ảnh). Để "Màn hình thật của máy" thì trang web thấy đúng màn hình của bạn, vốn là một chỗ dễ lộ (ví dụ máy Mac giả làm Windows mà màn hình lại là của MacBook).
  - Khi giả màn hình, hồ sơ đó tắt tính năng cách ly trang theo tên miền của Chromium, nên kém an toàn hơn một chút trước trang độc hại.
  - Cửa sổ trình duyệt mở vừa trong màn hình giả. Đừng kéo cửa sổ to hơn màn hình giả (ví dụ phóng to toàn màn hình trên màn 4K), vì trang sẽ thấy cửa sổ to hơn cả màn hình.
- **GPU, RAM, nhiễu canvas, âm thanh, font:** nhân trình duyệt tự chọn theo **seed** của hồ sơ (một mã ngẫu nhiên sinh khi tạo). Seed giữ nguyên nên trang web thấy cùng một "máy" mỗi lần bạn mở hồ sơ. Không gõ tay tên GPU được: bản nhân hiện tại đã bỏ tuỳ chọn này.

**Xem trang web sẽ thấy gì.** Mở một hồ sơ đã tạo: ô **Trang web sẽ thấy** trong phần Dấu vân tay hiện GPU, số nhân CPU, RAM, màn hình, hệ điều hành, múi giờ, ngôn ngữ và User-Agent. App mở ẩn nhân trong vài giây để đo thật, không đụng dữ liệu của hồ sơ, nên đo được cả khi hồ sơ đang chạy. Tên GPU cũng hiện dưới tên hồ sơ trong danh sách.

- **Đo lại:** đo theo thiết lập đã lưu (sửa xong nhớ bấm Lưu trước).
- **Đổi vân tay:** tạo seed mới, nên GPU, CPU, RAM và các nhiễu đều đổi, rồi đo lại ngay. Bấm đến khi ra cấu hình ưng ý. Với hồ sơ đã đăng nhập tài khoản, đổi vân tay giống như đăng nhập từ một máy khác, nên app hỏi lại trước khi đổi.

**Extension:** nếu thư viện có extension, tick những cái muốn nạp cho hồ sơ này.

Bấm **Tạo hồ sơ**.

**Sửa hồ sơ:** bấm vào dòng hồ sơ trong danh sách để mở bảng chi tiết, sửa, rồi bấm **Lưu thay đổi**. Thay đổi proxy, dấu vân tay hay extension của hồ sơ đang chạy có hiệu lực từ lần khởi động sau.

![Bảng chi tiết hồ sơ](huong-dan/03-chi-tiet.png)

**Xoá hồ sơ:** trong bảng chi tiết, bấm **Xoá hồ sơ**. Toàn bộ dữ liệu trình duyệt của hồ sơ (cookie, phiên đăng nhập, dữ liệu ví) bị xoá theo và không khôi phục được. Hồ sơ đang chạy phải dừng trước.

## 5. Khởi động và dừng hồ sơ

Bấm nút ▷ ở cuối dòng để khởi động; nút chuyển thành ▢ để dừng. Trong bảng chi tiết cũng có nút **Khởi động** / **Dừng**.

Cột **Trạng thái** cho biết:

| Trạng thái | Nghĩa |
|---|---|
| ● Sẵn sàng | Hồ sơ đang tắt. |
| ● Đang chạy | Cửa sổ trình duyệt của hồ sơ đang mở. |
| ● Đang chạy ẩn | Hồ sơ đang chạy không có cửa sổ, thường do app tạm mở để nhập hay xuất cookie, hoặc do một script chạy ẩn. |

- Đóng cửa sổ cuối cùng của hồ sơ (hoặc tab cuối cùng) cũng là dừng hồ sơ, trên cả macOS lẫn Windows. Trên macOS app mất khoảng 2 giây để nhận ra rồi tự dừng.
- **Proxy chết thì hồ sơ không mở**, và app báo proxy nào không kết nối được. App không bao giờ tự chuyển sang kết nối trực tiếp, để IP thật của bạn không bị lộ.
- **WebRTC hiện IP của proxy.** Lúc mở hồ sơ có proxy, app tra IP của proxy (qua chính proxy đó) rồi cho WebRTC báo đúng IP này, giống một trình duyệt Chrome thường đứng sau proxy. IP thật và IP mạng nội bộ không bao giờ lộ ra qua WebRTC. Nếu không tra được IP, app dùng IP của lần kiểm tra proxy gần nhất; không có cả hai thì WebRTC không báo IP nào. Với proxy xoay IP, WebRTC giữ IP của lúc mở hồ sơ.
- **DNS đi qua proxy.** Tên miền bạn truy cập được proxy phân giải, máy bạn không tự hỏi DNS của nhà mạng.
- Mỗi hồ sơ chỉ mở được một lần một lúc. Nhiều hồ sơ khác nhau thì mở cùng lúc thoải mái.
- Thoát app sẽ dừng mọi hồ sơ đang chạy.

## 6. Làm việc với nhiều hồ sơ một lúc

**Tạo hàng loạt.** Bấm **Tạo hàng loạt** ở trang Hồ sơ.

![Tạo hàng loạt](huong-dan/06-tao-hang-loat.png)

- **Mẫu tên:** `{n}` được thay bằng số thứ tự. Ví dụ `AMZ-US-{n}` với số lượng 10 cho `AMZ-US-01` … `AMZ-US-10`. Không có `{n}` thì số được nối vào cuối tên.
- **Gán lần lượt các proxy chưa dùng:** mỗi hồ sơ mới nhận một proxy chưa hồ sơ nào dùng. Nếu không đủ proxy thì app không tạo hồ sơ nào và báo cần bao nhiêu, đang có bao nhiêu.
- **Đặt múi giờ và ngôn ngữ theo proxy:** cần kiểm tra proxy trước (trang Proxy > **Kiểm tra tất cả**).
- Tối đa 500 hồ sơ một lần.

**Sửa nhiều hồ sơ cùng lúc.** Tick ô vuông đầu các dòng (ô ở tiêu đề bảng chọn tất cả). Thanh thao tác hiện ở đáy màn hình:

![Thanh thao tác hàng loạt](huong-dan/05-hang-loat.png)

| Nút | Việc làm |
|---|---|
| **Gán nhóm** | Chuyển các hồ sơ đã chọn vào nhóm ở ô bên cạnh. |
| **Gán proxy** | Cho mọi hồ sơ đã chọn dùng proxy ở ô bên cạnh. Chọn "Không dùng proxy" sẽ hỏi lại vì hồ sơ sẽ đi bằng IP thật. |
| **Gán proxy chưa dùng** | Mỗi hồ sơ nhận một proxy chưa ai dùng. App hỏi lại nếu có hồ sơ đang có proxy. |
| **Múi giờ theo proxy** | Đặt múi giờ, ngôn ngữ của từng hồ sơ theo kết quả kiểm tra proxy của nó. Hồ sơ không có proxy, hoặc proxy chưa kiểm tra, được bỏ qua và liệt kê lại. |

Bấm ✕ ở đầu thanh để bỏ chọn.

## 7. Nhóm

Trang **Nhóm**: gõ tên, bấm **Thêm nhóm**. Bút chì để đổi tên, thùng rác để xoá.

![Nhóm](huong-dan/10-nhom.png)

- Xoá nhóm **không xoá hồ sơ**, chỉ chuyển chúng về "Chưa gán nhóm".
- Ở trang Hồ sơ, ô **Tất cả nhóm** cạnh ô tìm kiếm lọc danh sách theo nhóm.

## 8. Nhập và xuất cookie

Mở bảng chi tiết của hồ sơ > tab **Cookie**.

![Cookie](huong-dan/04-cookie.png)

**Nhập.** Dán nội dung cookie vào ô, hoặc bấm **Chọn file .json hoặc .txt…**, rồi bấm **Nhập cookie**.

- App nhận JSON (kiểu xuất của các extension cookie như Cookie-Editor, EditThisCookie) và Netscape `cookies.txt`.
- Mục sai được báo theo số thứ tự; mục đúng vẫn được nhập.
- **Hồ sơ đang tắt:** app tự mở ẩn hồ sơ, vẫn qua proxy của nó, nhập xong rồi đóng. Proxy chết thì báo lỗi, không nhập qua IP thật.
- **Cookie phiên** (không có hạn) chỉ nhập được khi hồ sơ đang chạy, vì chúng mất ngay khi đóng trình duyệt. Muốn nhập cả loại này thì khởi động hồ sơ trước.
- Giới hạn 5 MB và 10.000 cookie mỗi lần.

**Xuất.** Bấm **Xuất ra file JSON…** và chọn chỗ lưu. File nhập lại được vào hồ sơ khác bằng chính app.

> File cookie chứa **phiên đăng nhập**: ai có file là vào được tài khoản mà không cần mật khẩu. Giữ nó như giữ mật khẩu, đừng gửi qua chat hay để trong thư mục đồng bộ công khai.

## 9. Extension (ví crypto và các extension khác)

Trang **Extension** là thư viện dùng chung.

![Extension](huong-dan/11-extension.png)

**Thêm extension:**
- **Thêm file .crx/.zip…** cho file bạn tải về. File `.crx` giữ đúng ID gốc như trên Chrome Web Store, nên dữ liệu ví gắn theo ID không đổi.
- **Thêm từ thư mục…** cho extension đã giải nén.
- App sao chép extension vào thư mục dữ liệu của nó. Sửa thư mục gốc sau đó không có tác dụng.
- App chưa tải được extension thẳng từ Chrome Web Store: bạn tự tải file `.crx` hoặc `.zip` về.

**Cập nhật extension lên bản mới:** tải file `.crx`/`.zip` bản mới về, bấm **Cập nhật** ở dòng của extension rồi chọn file (biểu tượng thư mục bên cạnh để chọn thư mục đã giải nén).
- App thay file ngay tại chỗ, nên **ID extension giữ nguyên**: dữ liệu của extension trong từng hồ sơ (ví, cài đặt) và việc gán cho nhóm, hồ sơ đều còn nguyên.
- Dừng các hồ sơ đang dùng extension đó trước khi cập nhật. Hồ sơ nhận bản mới từ lần mở sau.
- Nếu file `.crx` là của một extension khác (khác ID), app từ chối để tránh thay nhầm.
- **Đừng xoá rồi thêm lại** để cập nhật: extension thêm từ `.zip` hoặc thư mục sẽ nhận ID mới, và dữ liệu ví cũ trong các hồ sơ không còn gắn với nó nữa.

**Gán extension:**
- Cho **một hồ sơ:** trong bảng chi tiết của hồ sơ, tick extension ở phần **Extension**.
- Cho **cả nhóm:** ở cuối trang Extension, tick theo từng nhóm. Mọi hồ sơ trong nhóm đều nạp extension đó; trong bảng chi tiết hồ sơ chúng hiện dạng đã tick kèm chữ "từ nhóm".
- Thay đổi có hiệu lực từ lần khởi động sau của hồ sơ.

> App không kiểm chữ ký của file `.crx`. Chỉ thêm extension từ nguồn bạn tin, nhất là extension ví.

## 10. Tự giải captcha bằng CapMonster

App tích hợp sẵn [CapMonster Cloud](https://capmonster.cloud), dịch vụ giải captcha trả phí (reCAPTCHA, Cloudflare Turnstile, GeeTest, captcha chữ…). Bạn cần tự tạo tài khoản và nạp tiền trên trang của họ để có **API key**.

**Cài một lần**, ở trang **Cài đặt** → thẻ **CapMonster (giải captcha)**:
1. Dán API key vào ô **API key** rồi bấm **Lưu**. App mã hoá key và không bao giờ hiện lại; ngay sau khi lưu, app kiểm tra key với CapMonster và hiện số dư (hoặc báo lỗi nếu key sai).
2. Bấm **Cài extension**. App tải extension chính thức của CapMonster theo link trong tài liệu của họ và đưa vào thư viện extension. Bấm **Cập nhật extension** khi muốn lên bản mới; việc gán cho nhóm/hồ sơ và thiết lập của extension trong từng hồ sơ được giữ nguyên.
3. Gán extension **CapMonster Cloud** cho nhóm (trang **Extension**) hoặc cho từng hồ sơ, như mọi extension khác.

**Khi dùng:** mỗi lần mở hồ sơ, app tự nạp key vào extension, nên bạn không phải gõ key trong từng hồ sơ. Gặp captcha thì extension tự giải. Bật/tắt từng loại captcha trong cửa sổ của extension (biểu tượng CapMonster trên thanh công cụ).

Lưu ý:
- Đổi hoặc xoá key trong Cài đặt có hiệu lực từ lần mở hồ sơ sau. Hồ sơ nào bạn **tự gõ key** trong cửa sổ extension thì extension dùng key đó thay vì key của app.
- Mỗi lần giải đều trừ tiền trong tài khoản CapMonster của bạn.
- Nếu app không tự tải được extension (CapMonster đổi link), tải file zip theo hướng dẫn trên docs.capmonster.cloud rồi thêm ở trang Extension bằng **Thêm file .crx/.zip…**; app vẫn tự nạp key cho nó.

**Cho script tự động hoá:** lệnh `bf captcha balance` và `bf captcha solve '<task JSON>'`, công cụ MCP `captcha_balance`, `solve_captcha`, và REST `GET /v1/captcha/balance`, `POST /v1/captcha/solve`. Script không cần biết key; app gọi CapMonster bằng key đã lưu. Định dạng task theo tài liệu API của CapMonster (xem [README](../README.md)).

## 11. Tự động hoá: Playwright, lệnh bf, trợ lý AI

Khi app đang mở, nó chạy một **API cục bộ** tại `http://127.0.0.1:47800`, chỉ máy bạn gọi được. Trang **Cài đặt** cho biết địa chỉ và có nút **Hiện file token**.

![Cài đặt](huong-dan/12-cai-dat.png)

Ba cách dùng:

- **Playwright / Puppeteer:** khởi động hồ sơ qua API để lấy địa chỉ CDP (`ws://127.0.0.1:…`), rồi nối vào bằng `chromium.connectOverCDP(địa_chỉ)`.
- **Lệnh `bf`** trong Terminal. Lệnh nằm sẵn trong app, không cần cài thêm: `"/Applications/Browser Fingerprint.app/Contents/MacOS/bf" list` để liệt kê hồ sơ, hoặc `... bf start <mã> --headless` để chạy ẩn và in địa chỉ CDP.
- **Trợ lý AI** (Claude Code và các trợ lý hỗ trợ MCP): gắn bằng `claude mcp add browser-fingerprint -- "/Applications/Browser Fingerprint.app/Contents/MacOS/bf" mcp`. Có 14 công cụ để tạo, khởi động, dừng hồ sơ, nhập, xuất cookie và giải captcha qua CapMonster.

Cách cài và ví dụ đầy đủ nằm trong [README](../README.md), mục "API cục bộ, CLI và MCP".

Lưu ý an toàn:
- **File token tương đương mật khẩu:** ai đọc được nó là điều khiển được mọi hồ sơ và lấy được cookie. Xoá file rồi mở lại app để đổi token.
- **Địa chỉ CDP của hồ sơ đang chạy không có mật khẩu:** chương trình nào trên máy cũng nối vào được trong lúc hồ sơ chạy.
- **Chỉ gắn MCP vào trợ lý AI bạn tin:** nó xoá được hồ sơ và gỡ được proxy.

## 12. Mẹo để không bị lộ

- **Một hồ sơ, một proxy.** Đừng cho hai tài khoản cùng nền tảng dùng chung proxy.
- **Múi giờ và ngôn ngữ khớp với proxy.** Proxy Nhật mà múi giờ Việt Nam là dấu hiệu bất thường. Dùng nút "Dùng múi giờ của proxy", hoặc "Múi giờ theo proxy" khi sửa hàng loạt.
- **Kiểm tra proxy trước khi dùng**, nhất là proxy mua theo lô.
- **Để hệ điều hành giả trùng máy thật.**
- **Kiểm tra lại dấu vân tay:** mở một hồ sơ, vào các trang như browserleaks.com hoặc creepjs, xem IP, múi giờ, WebRTC có khớp proxy không.
- **Không đăng nhập cùng một tài khoản ở hai hồ sơ.**
- **Không dùng hồ sơ cho ví crypto giá trị lớn.** Nhân trình duyệt là bản build của bên thứ ba.

Nhiều nền tảng cấm dùng nhiều tài khoản trong điều khoản dịch vụ; việc tuân thủ là trách nhiệm của bạn.

## 13. Dữ liệu nằm ở đâu, sao lưu thế nào

Mọi thứ (danh sách hồ sơ, proxy, dữ liệu trình duyệt từng hồ sơ, extension, nhân) nằm trong:

- **macOS:** `~/Library/Application Support/Browser Fingerprint`
- **Windows:** `%APPDATA%\Browser Fingerprint`

Sao lưu: **thoát app** rồi chép cả thư mục này.

- Mật khẩu proxy được mã hoá bằng kho khoá của chính máy đó. Chép sang máy khác thì phải nhập lại mật khẩu proxy.
- Gỡ app không xoá thư mục này. Muốn xoá sạch thì xoá thư mục bằng tay.

## 14. Câu hỏi thường gặp

**Bấm khởi động thì báo "Proxy … không kết nối được".**
Proxy đang chết hoặc sai địa chỉ, tài khoản. Vào trang Proxy bấm kiểm tra để xem lý do, rồi đổi proxy cho hồ sơ.

**Kiểm tra proxy báo "giới hạn tốc độ".**
Dịch vụ tra IP giới hạn khoảng 45 lần mỗi phút. Chờ một phút rồi kiểm tra lại những proxy đó.

**Nhập cookie xong vẫn không đăng nhập được.**
Thường do cookie phiên bị bỏ qua vì hồ sơ đang tắt. Khởi động hồ sơ rồi nhập lại. Cũng có thể trang web gắn phiên đăng nhập với IP: dùng proxy cùng vùng với nơi cookie được lấy.

**Extension không hiện trong hồ sơ.**
Extension chỉ nạp khi khởi động. Dừng hồ sơ rồi khởi động lại.

**Một hồ sơ hiện "Đang chạy ẩn" mà tôi không mở.**
App đang tạm mở hồ sơ đó để nhập hoặc xuất cookie, hoặc một script đã khởi động nó qua API. Bấm dừng nếu cần.

**Tôi mở cả bản cài và bản chạy từ mã nguồn (`pnpm tauri dev`).**
Hai bản dùng chung một thư mục dữ liệu và cổng 47800. Chỉ mở một bản mỗi lúc.

**Tôi đóng cửa sổ rồi mà app vẫn chạy.**
Đúng thiết kế trên macOS: nút đỏ chỉ đóng cửa sổ, app, API và các hồ sơ đang chạy vẫn chạy nền. Bấm biểu tượng trên Dock để mở lại cửa sổ. Muốn tắt hẳn: **Cmd+Q**.

**Tôi dùng Windows, có bản 2.0 không?**
Có, từ bản 2.0.0 (`Browser-Fingerprint-2.0.0-x64-setup.exe`). Bản này chưa được thử trên máy Windows thật: sao lưu dữ liệu trước khi nâng cấp, xem [mục 15](#15-nâng-cấp-từ-1x-lên-20).

**Thanh bên ghi "API lỗi".**
Thường do cổng 47800 đang bị chương trình khác dùng (ví dụ đang mở hai app). Trang Cài đặt ghi lý do cụ thể. App vẫn dùng bình thường, chỉ API không chạy.

## 15. Nâng cấp từ 1.x lên 2.0

Bản 2.0 là app viết lại bằng Rust và Tauri (thay cho Electron của bản 1.x). Giao diện và chức năng giữ nguyên, nhưng nhẹ hơn nhiều: khi chưa mở hồ sơ nào và cửa sổ đã đóng, app chạy nền khoảng 70 MB RAM (bản 1.x khoảng 260–370 MB). Khi cửa sổ đang mở, app dùng khoảng 160 MB. Bộ cài khoảng 9 MB. Có cho macOS chip Apple và Windows 64-bit.

**Cách nâng cấp trên macOS.**
1. Thoát bản 1.x (Cmd+Q).
2. Mở file `Browser Fingerprint_2.0.0_aarch64.dmg`, kéo **Browser Fingerprint.app** vào Applications, chọn **Thay thế** (Replace).
3. Mở app. Lần đầu bấm chuột phải > **Mở** > **Mở** vì app không có chữ ký số.

Dữ liệu được giữ nguyên: cùng thư mục `~/Library/Application Support/Browser Fingerprint`, cùng cổng API 47800, cùng token. Hồ sơ, proxy, extension, cookie và script đang gọi API đều chạy tiếp, không phải cấu hình lại. Nhân trình duyệt đã tải cũng dùng lại.

**Keychain hỏi một lần.** macOS hỏi quyền đọc khoá **"Browser Fingerprint Safe Storage"** (khoá giải mã mật khẩu proxy và key CapMonster mà bản 1.x đã lưu). Nhập mật khẩu máy và bấm **Luôn cho phép** (**Always Allow**). Chọn "Luôn cho phép" thì lần sau không hỏi nữa.

**Đóng cửa sổ không tắt app.** Bấm nút đỏ chỉ đóng cửa sổ; app, API và các hồ sơ đang chạy vẫn chạy nền. Bấm biểu tượng trên Dock để mở lại cửa sổ (giao diện tải lại). Muốn tắt hẳn: **Cmd+Q**, mọi hồ sơ sẽ được dừng gọn.

**Lệnh `bf` và MCP.** Lệnh `bf` nằm sẵn trong app: `/Applications/Browser Fingerprint.app/Contents/MacOS/bf`. Các lệnh `node packages/api/dist/...` của bản 1.x không còn nữa; dùng `bf` thay thế. Với trợ lý AI:

```bash
claude mcp add browser-fingerprint -- "/Applications/Browser Fingerprint.app/Contents/MacOS/bf" mcp
```

**Về bản beta (2.0.0-beta.1).** Nếu bạn từng thử bản beta, nó là một app riêng tên **Browser Fingerprint Beta**, có dữ liệu riêng ở `~/Library/Application Support/Browser Fingerprint Beta` và cổng API **47801**. Bản beta không bao giờ ghi vào dữ liệu bản 1.x. Bạn có thể giữ nó hoặc xoá app và thư mục dữ liệu của nó. Khi chạy `bf` từ trong app beta, lệnh tự nhắm tới bản beta (cổng 47801 và token của nó), trừ khi bạn đặt `BF_API_PORT` hoặc `BF_API_TOKEN_FILE`.

**Cách nâng cấp trên Windows** (bản Windows chưa được thử trên máy thật).
1. **Sao lưu** thư mục `%APPDATA%\Browser Fingerprint` (dán đường dẫn này vào thanh địa chỉ của File Explorer, chép cả thư mục sang chỗ khác).
2. Thoát bản 1.x, rồi gỡ nó trong **Settings > Apps**. Gỡ bản 1.x không xoá thư mục dữ liệu.
3. Chạy `Browser-Fingerprint-2.0.0-x64-setup.exe`. SmartScreen cảnh báo thì bấm **Thông tin thêm** > **Vẫn chạy**.

Bản 2.0 dùng cùng thư mục dữ liệu, cổng 47800 và token. Nếu nó không giải mã được dữ liệu cũ, mật khẩu proxy và key CapMonster phải nhập lại; hồ sơ, cookie và extension vẫn còn. Lệnh `bf.exe` nằm trong thư mục cài app (mặc định `%LOCALAPPDATA%\Browser Fingerprint`).

**Gặp lỗi?** Ghi lại thông báo lỗi và các bước đã làm. Muốn quay về bản 1.x, cài lại bản 1.0.1 (dmg hoặc file .exe); thư mục dữ liệu vẫn dùng chung. Trên Windows, nếu dữ liệu đã hỏng thì chép lại bản sao lưu.

## 16. Chạy trên server Linux

Ngoài app máy tính, Browser Fingerprint chạy được **không màn hình** trên VPS Linux: giao diện web, API `/v1` và CDP từ xa cho Playwright/Puppeteer. Mọi hồ sơ chạy headless trên server.

**Trạng thái kiểm thử:** bản Linux được kiểm tự động trên Ubuntu 24.04 (máy chạy GitHub Actions), gồm cài bằng `install.sh`, mở hồ sơ bằng nhân thật và bộ test Playwright. Đã chạy thử trên một VPS Ubuntu 24.04 thật: cài bằng `install.sh`, cài nhân, rồi điều khiển hồ sơ headless bằng Playwright từ máy khác qua SSH tunnel và proxy CDP. Đường HTTPS qua Caddy với tên miền thật chưa được thử. Debian 12 và Ubuntu 22.04 là mục tiêu hỗ trợ nhưng chưa được kiểm.

### Yêu cầu

- Debian 12 hoặc Ubuntu 22.04+ (x86_64), có systemd, quyền root.
- Từ 2 GB RAM trở lên. Server rảnh chỉ khoảng 10 MB; mỗi hồ sơ headless đang mở thêm vài trăm MB (xem phần RAM bên dưới).
- Một tên miền có bản ghi A trỏ về IP của VPS (nếu muốn có HTTPS). Không có tên miền thì dùng SSH tunnel.
- Mở cổng **80** (Let's Encrypt cấp chứng chỉ) và **9443** (giao diện web và API qua HTTPS), cả ở firewall của VPS lẫn nhà cung cấp. Cổng 47800 chỉ nghe trên 127.0.0.1, không mở ra ngoài.

### Cài đặt

Gói `Browser-Fingerprint-<phiên bản>-linux-x64.tar.gz` sẽ có ở trang phát hành (Releases) khi bản Linux được công bố. Có thể tự build gói này (xem [README](../README.md), mục "Build trên Linux"). Hiện tại workflow `linux-server` trên GitHub Actions tạo gói ở mục Artifacts, tên `linux-x64`: đó là file **zip**, giải nén trước để ra file `.tar.gz` và `SHA256SUMS`. Rồi:

```bash
sha256sum -c SHA256SUMS      # phải báo OK
tar -xzf Browser-Fingerprint-*-linux-x64.tar.gz
sudo ./install.sh --domain bf.example.com
```

Script cài thư viện hệ thống và font, tạo user `bf`, dịch vụ systemd `bf-server`, Caddy (lấy chứng chỉ Let's Encrypt) và hỏi mật khẩu cho giao diện web. Tuỳ chọn khác:

- `--port P`: cổng công khai thay cho 9443. `--port 443` được hỗ trợ: khi đó địa chỉ không có số cổng (`https://bf.example.com`) và chỉ cần mở cổng 80 và 443.
- Caddy: script ghi site vào `/etc/caddy/bf-server.caddy` và thêm đúng một dòng `import /etc/caddy/bf-server.caddy` vào `/etc/caddy/Caddyfile` (không ghi đè phần còn lại; Caddyfile cũ được sao lưu thành `Caddyfile.bak-bf` trước lần sửa đầu). `--uninstall` gỡ cả hai.
- Nếu mở hồ sơ báo "error while loading shared libraries" (hoặc cài nhân báo "Nhân trình duyệt không chạy được"), máy thiếu thư viện hệ thống: chạy lại `install.sh` để cài đủ.
- `--skip-password`: bỏ qua bước đặt mật khẩu (đặt sau bằng `set-password`).
- Không có `--domain`: không cài Caddy, server chỉ nghe `127.0.0.1:47800` (dùng SSH tunnel bên dưới).

Trên Ubuntu 24.04+ (chặn user namespace cho user thường), script ghi thêm profile AppArmor `/etc/apparmor.d/bf-chrome` để sandbox của Chromium vẫn **bật** cho nhân của `bf`.

### Đăng nhập web

Mở `https://bf.example.com:9443` và nhập mật khẩu đã đặt lúc cài. Lần đầu vào, bấm cài nhân Chromium (tải khoảng 146 MB). Đổi hoặc đặt lại mật khẩu bằng lệnh `bf` ở mục tiếp theo (`set-password`).

### Token API và lệnh bf

Lệnh `bf` trên VPS phải chạy bằng user `bf` (user này sở hữu thư mục dữ liệu):

```bash
sudo -u bf bf server set-password       # đặt lại mật khẩu web
sudo -u bf bf server token --show       # in token API
# nếu đang là root: runuser -u bf -- bf server token --show
```

Không có `--show`, lệnh chỉ in đường dẫn file token (`/var/lib/browser-fingerprint/api-token`). Token dùng làm `Authorization: Bearer <token>` cho API `/v1`; giữ như mật khẩu.

### SSH tunnel (không tên miền)

Nếu không có tên miền, giữ cổng local là **47800**:

```bash
ssh -L 47800:127.0.0.1:47800 user@vps
```

Rồi mở `http://127.0.0.1:47800` trên máy bạn. Cổng local phải là 47800: server chỉ chấp nhận request có `Host` đúng với nó (trừ tên miền công khai đã cấu hình).

### Playwright và Puppeteer từ xa

Khi khởi động hồ sơ qua API (`POST /v1/profiles/<mã>/start`), kết quả có thêm `remoteCdpUrl` (khi đã cấu hình tên miền). Đó là địa chỉ `wss://` qua proxy CDP của server; kết nối kèm token:

Lưu script dạng `.mjs` (ES module, dùng được `await` ở mức cao nhất):

```js
// chay.mjs  (BF_TOKEN: token API; ID: mã hồ sơ)
import { chromium } from 'playwright-core';

const base = 'https://bf.example.com:9443';
const token = process.env.BF_TOKEN;
const res = await fetch(`${base}/v1/profiles/${process.env.ID}/start`, {
  method: 'POST',
  headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
  body: '{}',
});
const { remoteCdpUrl } = await res.json();

const browser = await chromium.connectOverCDP(remoteCdpUrl, {
  headers: { Authorization: `Bearer ${token}` },
});
const context = browser.contexts()[0];   // chính là hồ sơ (cookie, vân tay)
const page = await context.newPage();
await page.goto('https://example.com');
```


Dùng `browser.contexts()[0]`. `browser.newContext()` tạo ngữ cảnh ẩn danh không có dữ liệu của hồ sơ. `browser.close()` chỉ ngắt kết nối; hồ sơ vẫn chạy cho tới khi bạn dừng nó bằng API hoặc giao diện. `cdpUrl` (`ws://127.0.0.1:<cổng Chromium>`) chỉ dùng được từ chính VPS. Qua SSH tunnel hoặc từ máy khác phải dùng `remoteCdpUrl` (proxy CDP).

**Playwright đã kiểm** (playwright-core 1.65.2, `connectOverCDP`, cả hai đường: `cdpUrl` trực tiếp trên VPS và `remoteCdpUrl` qua proxy):

| Tính năng | Kết quả | Ghi chú |
|---|---|---|
| `goto` + title, gõ + bấm | PASS | |
| `evaluate`, User-Agent | PASS | User-Agent không có chữ "Headless" |
| Chụp ảnh (`fullPage`), `pdf` | PASS | |
| Đọc/ghi cookie (`context.addCookies/cookies`, `document.cookie`) | PASS | |
| Chặn/giả request (`page.route`) | PASS | |
| Tab mới (`target=_blank`, `context.newPage`) | PASS | |
| `setInputFiles` (đường dẫn file hoặc buffer) | PASS | Playwright gửi nội dung file, chạy được cả khi script ở máy khác |
| Tải file bằng `fetch` trong trang | PASS | Cách làm thay cho `saveAs` |
| Múi giờ, ngôn ngữ của hồ sơ | PASS | `Intl` có thể báo bí danh `Asia/Saigon` cho `Asia/Ho_Chi_Minh` |
| `download.saveAs()` / `download.path()` | GIỚI HẠN | Xem dưới |
| `recordVideo`, `recordHar` | GIỚI HẠN | Chỉ đặt được khi tạo context mới, không đặt được trên context của hồ sơ (do cách `connectOverCDP` hoạt động, không riêng server này) |

**Tải file.** Với `connectOverCDP`, Playwright bảo trình duyệt lưu file vào một thư mục phía máy chạy script; trình duyệt trên server không ghi vào đó được (khác máy, hoặc `/tmp` riêng của dịch vụ). Cách làm thay: đọc nội dung file ngay trong trang rồi tự ghi ra:

```js
import fs from 'node:fs/promises';

const urlTaiVe = 'https://example.com/file.zip';
const b64 = await page.evaluate(async (url) => {
  const buf = new Uint8Array(await (await fetch(url)).arrayBuffer());
  let s = '';
  for (const c of buf) s += String.fromCharCode(c);
  return btoa(s);
}, urlTaiVe);
await fs.writeFile('file.bin', Buffer.from(b64, 'base64'));
```

Hoặc `context.request.get(url)` (dùng chung cookie của hồ sơ) rồi `.body()`.

### Vân tay và font trên Linux

Hồ sơ mới mặc định theo hệ điều hành của máy chủ (Linux). Giả Windows hoặc macOS dễ lộ qua font: VPS chỉ có bộ font của Linux (Liberation, Noto), không có Arial, Segoe UI, SF… như máy thật. Nếu phải giả, hãy tự kiểm lại bằng browserleaks hoặc creepjs. Xem thêm mục [12](#12-mẹo-để-không-bị-lộ).

### RAM

Đo trên máy GitHub Actions (cộng RSS của `bf-server` và mọi tiến trình con): server rảnh khoảng **9,6 MB**; với **1 hồ sơ headless** đang mở khoảng **850 MB** (847 và 852 MB ở hai lần đo), phần lớn là các tiến trình của Chromium. Dự trù khoảng 1 GB cho mỗi hồ sơ chạy cùng lúc khi chọn cấu hình VPS. Đây là số đo trên CI, máy bạn có thể khác.

### Sao lưu

Toàn bộ dữ liệu (hồ sơ, `secret.key`, mật khẩu web, token, nhân) nằm ở `/var/lib/browser-fingerprint`. **Mất `secret.key` thì không giải mã được mật khẩu proxy đã lưu.** Dừng dịch vụ rồi chép thư mục:

```bash
sudo systemctl stop bf-server
sudo tar -czf bf-backup.tar.gz -C /var/lib browser-fingerprint
sudo systemctl start bf-server
```

File backup chứa khoá và token: giữ như mật khẩu. Cấu hình (`data_dir`, `port`, `public_host`) nằm ở `/etc/browser-fingerprint/server.toml`.

### Gỡ cài đặt

```bash
sudo ./install.sh --uninstall            # giữ dữ liệu
sudo ./install.sh --uninstall --purge    # xoá luôn dữ liệu, cấu hình và user bf
```
