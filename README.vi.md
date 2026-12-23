# Fathom

Theo dõi hệ thống trên thanh trên cùng của GNOME Shell 50, gần như không tốn tài nguyên và không bao giờ bắt shell phải chờ.
[English](README.md)

![Thanh trên cùng và menu, giao diện tối và sáng](docs/images/menu.png)

- **Theo dõi được**: tải và xung nhịp từng nhân, tải hệ thống, RAM, swap và zram, nhiệt độ, quạt, điện áp, công suất, mạng,
  sóng Wi-Fi, ổ đĩa và phân vùng, pin, card đồ hoạ NVIDIA, AMD, Intel, thời gian chạy.
- **Tự chọn mục trên thanh**: bấm vào một dòng trong menu để ghim, xếp thứ tự trong phần cài đặt. Chữ số rộng bằng nhau nên
  thanh không bị xê dịch.
- **Menu gọn**: mỗi phần của máy là một thẻ kèm biểu đồ ngắn, bấm để mở chi tiết.
- **Nhẹ**: một dịch vụ Rust nhỏ chỉ đọc những mục đang hiện, và không đọc gì khi thanh bị che hay màn hình khoá.
- **Khó hỏng**: cảm biến treo, card ngủ, thiết bị cắm rút hay dịch vụ chết chỉ làm mất một giá trị trong chốc lát, không ảnh
  hưởng tới desktop. Card đồ hoạ đang ngủ không bao giờ bị đánh thức để đo.

## Cài đặt

Cần GNOME Shell 50 trên Wayland. Tải `.deb` ở trang [releases](https://github.com/hotamago/fathom/releases), hoặc tự build (cần
Rust, Node 22, gettext):

```sh
git clone https://github.com/hotamago/fathom && cd fathom
scripts/install.sh          # cài cho user hiện tại, không cần root
```

Đăng xuất rồi đăng nhập lại một lần, sau đó:

```sh
gnome-extensions disable Vitals@CoreCoding.com   # nếu đang dùng Vitals
gnome-extensions enable fathom@hotamago.github.io
```

Lần chạy đầu, Fathom lấy lại các mục đã ghim, vị trí, đơn vị và nhịp cập nhật của
[Vitals](https://github.com/corecoding/Vitals). Cài đặt của Vitals được giữ nguyên.

`scripts/uninstall.sh` gỡ mọi thứ trừ phần cài đặt, thêm `--purge` thì xoá cả phần đó.

## Dòng lệnh

`fathom snapshot` in mọi giá trị của máy, `fathom snapshot gpu fan` chỉ in một số mục. Lệnh này không cần dịch vụ đang chạy.

## Giới hạn

- Công suất bộ xử lý (RAPL) trên kernel hiện nay chỉ root đọc được. Fathom hiện mục này khi hệ thống cho phép.
- Tải của card Intel là phần thời gian card không nghỉ, không phải tải của từng engine.

## Đọc thêm

[Cách hoạt động](docs/ARCHITECTURE.md) · [Cài đặt](docs/SETTINGS.md) · [Giao diện D-Bus](docs/DBUS.md) ·
[Tham gia sửa](AGENTS.md) · [Thay đổi](CHANGELOG.md)

Giấy phép: GPL-2.0-or-later.
