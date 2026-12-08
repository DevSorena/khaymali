نسخهٔ سورس این راهنما: **0.40.0 (Vanguard Wave)** · مجوز: **MIT** · کانال تلگرام: **[t.me/nullroutedev](https://t.me/nullroutedev)**

این فایل برای کسی نوشته شده که **هیچ چیز از تانل، لینوکس و فیلترینگ بلد نیست**. هر دستور را خط به خط توضیح میدهد. اگر فقط همین را بخوانید و دستورها را کپی کنید، تانل بالا میآید.

English (short): [Jump to English](#english-short)

- مشخصات فنی: [docs/SPEC.md](docs/SPEC.md)
- پروتکل رادیویی و ضدسانسور SBS-X: [docs/SBSX_PROTOCOL_FA.md](docs/SBSX_PROTOCOL_FA.md)
- معرفی پروتکل‌ها و هستهٔ هوش v0.40 (Vanguard Wave): [IDEAS_v0.40_FA.md](IDEAS_v0.40_FA.md)
- تنظیمات پیشرفته: [docs/ADVANCED-FA.md](docs/ADVANCED-FA.md)
- امنیت: [SECURITY.md](SECURITY.md)
- تغییرات نسخه‌ها: [CHANGELOG.md](CHANGELOG.md)
- کانال رسمی تلگرام: [https://t.me/nullroutedev](https://t.me/nullroutedev)

---

## ۰. در یک جمله چیست؟

خایمالی یک **تونل رمزنگاری‌شدهٔ خالص (بدون وب‌پنل اضافه)** با هستهٔ Rust است. یک برنامه روی **سرور خارج** (اینترنت آزاد) و یک برنامه روی **سرور ایران** (یا هر جا که فیلتر است) اجرا می‌شود. ترافیک شما از ایران به خارج می‌رود، آنجا رمزگشایی می‌شود و به مقصد واقعی (سایت، تلگرام، …) می‌رسد.

شما **دو سرور لینوکس** لازم دارید. گوشی یا لپ‌تاپ فقط به سرور ایران وصل می‌شود.

```
گوشی / لپ‌تاپ
      │  SOCKS روی 127.0.0.1:1080  یا  پورت فوروارد
      ▼
سرور ایران   =  Entry     (ورودی)
      │  تونل رمزشده Noise_IK  (ZALZAL / SHABNAM / SANGAR / SBS-X / Auto / WSS / LTM)
      ▼
سرور خارج    =  Exit      (خروجی)
      │
      ▼
اینترنت آزاد (سایت‌ها)
```

نقش سوم اختیاری است: **Bridge**. فقط وقتی ایران مستقیم به خارج نمی‌رسد (مثلاً هنگام قطع بین‌الملل یا اینترانت ملی). مبتدی فعلاً Bridge نگذارد.

---

## ۱. کلماتی که همین‌جا یاد می‌گیرید

| کلمه | معنی ساده |
| --- | --- |
| **Entry** | برنامه روی سرور ایران. کاربر به این وصل می‌شود. |
| **Exit** | برنامه روی سرور خارج. ترافیک را به اینترنت آزاد می‌فرستد. |
| **کلید خصوصی** | رمز شما. مثل پسورد. هرگز برای کسی نفرستید. ۶۴ حرف هگز است. |
| **کلید عمومی** | قفلِ جفتِ همان کلید. فرستادنش امن است. باز هم ۶۴ حرف هگز. |
| **--allow** | روی Exit می‌گوید: فقط این کلید عمومی Entry حق ورود دارد. |
| **--exit-pub** | روی Entry می‌گوید: فقط به این کلید عمومی Exit وصل شو. |
| **حامل / carrier** | شکل ظاهری تونل روی سیم: `zalzal`، `shabnam`، `sangar`، `sbsx`، `auto`، `wss`، `ktunnel`، `udp`، `tcp+camo`، `spoof-wg` و … |
| **ZALZAL (`zalzal://`)** | پروتکل چندمسیره با کدینگ شبکهٔ `GF(256)` RLNC و پوشش ضد-آنتروپی (`entropy_guard`)؛ دریافت هر K تکه از هر ترکیبی از مسیرها جریان را با 0-RTT بازسازی می‌کند. |
| **SHABNAM (`shabnam://`)** | پروتکل بی‌هندشیک `0-RTT` و نامتقارن با ۳ پوشش بومی (`quic` / `rtp` / `dns`)، کلید چرخشی ۳۰ ثانیه‌ای، بلیت بازگشت رمزنگاری‌شده (`ReturnTicket`) و سکوت مطلق در برابر پروب فعال. |
| **SANGAR (`sangar://`)** | پروتکل TCP-443 ضدگیوتین جریان (مخصوص قطع کامل UDP) با اثرانگشت Chrome 131+، شکل‌دهندهٔ مارکوف ۳حالتهٔ وب و چرخش باتون رمزنگاری‌شده همگام با `Burn-Clock`. |
| **SBS-X** | حامل ویژهٔ محیط‌های بسیار خصمانه و رادیویی با کد تصحیح خطای `Cauchy RS-FEC`، بسته‌بندی بدون اثرانگشت و ارسال هم‌زمان روی دو مسیر (`P1+P2`). |
| **Camo** | تونل را شبیه ترافیک TLS یک سایت معمولی نشان می‌دهد تا کمتر فیلتر شود. |
| **Censor Forensics** | موتور تشخیص ۹ الگوی فیلترینگ (مثل `DPI-RST` و `BLACKOUT`) که به‌صورت خودکار پروفایل دفاعی را عوض می‌کند و به تلگرام هشدار می‌دهد. |
| **LTM (Linux Tunnel Manager)** | ماژول داخلی تونل‌های کرنل لینوکس (`GRE`، `IPIP`، `GRETAP`، `VXLAN`، `GENEVE`، `SIT`، `L2TPv3`، `WireGuard`) و `Khaymali Light`. |
| **SOCKS5** | یک نوع پروکسی. مرورگر یا تلگرام به `127.0.0.1:1080` وصل می‌شود. |
| **Autopilot** | اگر تونل کاملاً قطع شد، خودش بین exitها جابه‌جا می‌شود. |
| **هوش / Intelligence** | مدام کیفیت مسیر را اندازه می‌گیرد (تأخیر، قطعی، سرعت) و بهترین حامل را رتبه‌بندی می‌کند. |
| **systemd** | سرویسی که بعد از ریبوت سرور، برنامه را دوباره بالا می‌آورد. |
| **هگز** | عدد فقط با `0-9` و `a-f`. کلید خایمالی ۶۴ کاراکتر است. |

---

## ۲. قبل از هر کار این را بدانید

1. سیستم‌عامل هر دو سرور باید لینوکس باشد (**Ubuntu 22.04** یا **24.04** راحت‌تر است). ویندوز سرور نه.
2. پردازنده `amd64` یا `arm64`.
3. روی هر دو سرور باید `root` باشید (`sudo -i`).
4. ساعت دو سرور نباید بیشتر از حدود ۲ دقیقه اختلاف داشته باشد. اگر اختلاف زیاد باشد اتصال رد می‌شود.
5. پورت Exit (مثلاً `443` یا `4443` UDP/TCP) باید از ایران به خارج باز باشد. در فایروال خارج آن را باز کنید.
6. کلید خصوصی را در چت، اسکرین‌شات یا گیت‌هاب نگذارید.

**حداقل سخت‌افزار:** یک VPS کوچک خارج + یک VPS ایران. هر کدام ۱ هسته و ۵۱۲ مگابایت رم برای تست کافی است.

---

## ۳. نصب برنامه (روی هر دو سرور)

با `root` این یک خط را بزنید. اسکریپت، باینری و منوهای `khaymali-manager` و `khaymali-tui` را در `/usr/local/bin/` می‌گذارد:

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/khaymali/main/install.sh)
```

اگر اینترنت گیت‌هاب فیلتر است و فایل زیپ سورس را خودتان روی سرور آپلود کرده‌اید:

```bash
sudo apt update
sudo apt install -y curl ca-certificates build-essential pkg-config unzip python3
# اگر Rust 1.85+ ندارید: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
unzip -q khaymali-main.zip
cd khaymali-main
cargo build --release --locked --features full
sudo install -m 0755 target/release/khaymali /usr/local/bin/khaymali
sudo install -m 0755 scripts/khaymali-manager /usr/local/bin/khaymali-manager
sudo install -m 0755 scripts/khaymali-tui /usr/local/bin/khaymali-tui
```

چک کنید نصب شده:

```bash
khaymali version
```

باید شماره نسخه (مثلاً `khaymali 0.40.0`) را ببینید، نه `command not found`.

اختیاری (تنظیم هسته برای سرعت بیشتر، BBR و بافر):

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/khaymali/main/install.sh) --tune
```

برگرداندن همان تنظیم:

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/khaymali/main/install.sh) --revert-tune
```

---

## ۴. ساخت کلید — خط به خط

روی هر سرور جدا یک جفت کلید بسازید. کلید Exit و کلید Entry یکی نیستند:

```bash
khaymali keygen
```

خروجی شبیه این است (اعداد شما فرق دارد):

```
private:    aaaa....64 hex....
public:     bbbb....64 hex....
ui-tag:     ....
check-code: ....
sha256:     ....
```

| خط | چه کار کنید |
| --- | --- |
| **private** | فقط روی همان سرور بماند. این `--key` است. |
| **public** | این را به سرور مقابل می‌دهید. |
| **ui-tag و check-code** | برای چک چشمی در منو. برای بالا آمدن تونل لازم نیست. |
| **sha256** | اثرانگشت کلید عمومی. اگر شک دارید کلید درست را فرستاده‌اید، این را مقایسه کنید. |

یک راز جدا برای استتار (Camo) و رمزنگاری SBS-X. یک بار بسازید و همان رشته را هم روی Exit و هم روی Entry بگذارید:

```bash
khaymali secret
```

یک خط هگز چاپ می‌شود. آن را در جای امن کپی کنید. اسمش در دستورها `--camo-secret` است.

پوشهٔ امن:

```bash
sudo mkdir -p /etc/khaymali /var/lib/khaymali
sudo chmod 700 /etc/khaymali /var/lib/khaymali
```

---

## ۵. سرور خارج (Exit) — ساده‌ترین حالت

فرض: آی‌پی عمومی خارج `203.0.113.10` است. پورت `4440`. کلید خصوصی Exit را `EXIT_PRIVATE` و کلید عمومی Entry را `ENTRY_PUBLIC` گذاشته‌ایم.

### ۵.۱ معنی هر فلگ

```bash
sudo khaymali exit \
  --listen 0.0.0.0:4440 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC"
```

| خط | معنی |
| --- | --- |
| **sudo** | با دسترسی ریشه، چون پورت و سرویس سیستم می‌خواهد. |
| **khaymali exit** | «من خروجی هستم.» |
| **--listen 0.0.0.0:4440** | روی همه کارت‌شبکه‌ها، پورت ۴۴۴۰ گوش بده. `0.0.0.0` یعنی از اینترنت هم قبول کن، نه فقط localhost. |
| **--key "..."** | کلید خصوصی خود Exit. ۶۴ هگز. |
| **--allow "..."** | کلید عمومی Entry. اگر این را نگذارید برنامه اصلاً بالا نمی‌آید: `need at least one --allow`. |

می‌توانید به‌جای `--key` متغیر محیطی بگذارید (در فایل systemd راحت‌تر است):

```bash
export KHAYMALI_KEY="EXIT_PRIVATE"
```

فایروال (اگر `ufw` دارید):

```bash
sudo ufw allow 4440/tcp
sudo ufw allow 4440/udp
```

تست از خود سرور خارج:

```bash
ss -lntp | grep 4440
```

باید `khaymali` را در حالت `LISTEN` ببینید.

### ۵.۲ Camo + SBS-X روی Exit (پیشنهاد ویژه برای ایران)

**Camo** ترافیک TCP را شبیه HTTPS نشان می‌دهد و **SBS-X** روی UDP بدون هیچ امضای ثابت و با کد تصحیح خطای `RS-FEC` کار می‌کند تا در برابر `DPI-RST` و پکت‌لاس شدید مقاوم باشد:

```bash
sudo khaymali exit \
  --listen 0.0.0.0:443 \
  --sbsx-listen 0.0.0.0:4443 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-fallback "example.com:443"
```

| فلگ اضافه | معنی |
| --- | --- |
| **پورت 443** | پورت استاندارد HTTPS. فیلتر کمتر به آن گیر می‌دهد، ولی باید روی سرور آزاد باشد. |
| **--sbsx-listen 0.0.0.0:4443** | شنود پروتکل رادیویی/ضدسانسور SBS-X روی UDP پورت ۴۴۴۳ (فایروال UDP 4443 را باز کنید). |
| **--camo-secret** | همان خروجی `khaymali secret`. حداقل ۱۶ بایت (۳۲ هگز)؛ خروجی `secret` ۳۲ بایت است و درست است. |
| **--camo-fallback** | `میزبان:پورت` یک سایت واقعی. کلاینت‌های ناشناس به آنجا می‌روند. |

---

## ۶. سرور ایران (Entry) — ساده‌ترین حالت

SOCKS فقط روی خود سرور ایران باز می‌شود (`127.0.0.1`). یعنی از اینترنت کسی مستقیم به پروکسی شما وصل نمی‌شود. این عمدی و امن‌تر است. اگر از لپ‌تاپ خودتان می‌خواهید وصل شوید، یا روی سرور ایران مرورگر دارید، یا با SSH تونل می‌زنید (بخش ۱۰).

```bash
sudo khaymali entry \
  --key "ENTRY_PRIVATE" \
  --exit-pub "EXIT_PUBLIC" \
  --exit "203.0.113.10:4440" \
  --socks "127.0.0.1:1080"
```

| خط | معنی |
| --- | --- |
| **khaymali entry** | «من ورودی هستم.» |
| **--key** | کلید خصوصی Entry (نه کلید Exit). |
| **--exit-pub** | کلید عمومی Exit. اگر عوضی باشد، هندشیک رمز fail می‌شود. |
| **--exit "IP:PORT"** | آدرس سرور خارج. این همان `--listen` خروج است. |
| **--socks 127.0.0.1:1080** | پروکسی محلی. برنامه‌ها این را به‌عنوان SOCKS5 می‌گذارند. |

اگر Camo و SBS-X روی Exit روشن است، می‌توانید با پیشوند هوشمند `auto://` یا مستقیم `sbsx://` وصل شوید:

```bash
sudo khaymali entry \
  --key "ENTRY_PRIVATE" \
  --exit-pub "EXIT_PUBLIC" \
  --exit "sbsx://203.0.113.10:4443" \
  --exit "203.0.113.10:443" \
  --socks "127.0.0.1:1080" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-sni "example.com"
```

| فلگ | معنی |
| --- | --- |
| **sbsx://IP:4443** | اتصال مستقیم با پروتکل SBS-X (مقاوم در برابر DPI-RST و پکت‌لاس بالا). |
| **auto://IP:443** | انتخاب خودکار و هوشمند بهترین حامل بر اساس رتبه‌بندی زنده (`TransportRank`). |
| **--camo-sni** | اسمی که در سلام TLS دیده می‌شود. بهتر است با دامنهٔ fallback یا یک دامنهٔ واقعی هم‌خوان باشد. |

### تست خیلی کوچک

روی سرور ایران:

```bash
curl -sS --max-time 20 -x socks5h://127.0.0.1:1080 https://ifconfig.me
```

اگر آی‌پی چاپ‌شده همان آی‌پی سرور خارج باشد، تونل کار می‌کند. `socks5h` یعنی اسم دامنه هم از تونل رد شود (درست است). `socks5` بدون `h` گاهی DNS را لو می‌دهد.

---

## ۷. چند مسیر هم‌زمان + پالایش فیلترینگ + تلگرام (پیشنهاد واقعی)

اگر فقط یک `--exit` داشته باشید، برنامه چیزی برای عوض کردن ندارد. با دو یا بیشتر `--exit`، **Autopilot** و رتبه‌بندی زنده (`TransportRank`) به‌صورت خودکار فعال می‌شوند.

روی Exit:

```bash
sudo khaymali exit \
  --listen 0.0.0.0:443 \
  --sbsx-listen 0.0.0.0:4443 \
  --udp-listen 0.0.0.0:4440 \
  --ktunnel-listen 0.0.0.0:4441 \
  --wss-listen 0.0.0.0:8444 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-fallback "example.com:443"
```

| فلگ listen | حامل |
| --- | --- |
| **--listen** | TCP (و اگر camo باشد، TCP استتارشده) |
| **--sbsx-listen** | SBS-X (رادیویی / ضدسانسور با Cauchy RS-FEC و صفر اثرانگشت) |
| **--udp-listen** | UDP با بازیابی بسته |
| **--ktunnel-listen** | Ktunnel چندجریانی |
| **--wss-listen** | WebSocket روی TLS |

روی Entry (همراه با هشدار فوری تغییر وضعیت فیلترینگ در تلگرام):

```bash
sudo khaymali entry \
  --key "ENTRY_PRIVATE" \
  --exit-pub "EXIT_PUBLIC" \
  --socks "127.0.0.1:1080" \
  --pool 16 \
  --exit "sbsx://203.0.113.10:4443" \
  --exit "203.0.113.10:443" \
  --exit "udp://203.0.113.10:4440" \
  --exit "ktunnel://203.0.113.10:4441" \
  --exit "wss://203.0.113.10:8444" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-sni "example.com" \
  --alert-telegram "123456:ABCDEF:CHAT_ID" \
  --alert-proxy "socks5h://127.0.0.1:1080"
```

| خط | معنی |
| --- | --- |
| **--pool 16** | تا ۱۶ اتصال آماده به خارج نگه دار تا کلیک کاربر معطل هندشیک نشود. |
| **sbsx://P1:4443+P2:4443** | حالت Side-by-Side: ارسال هم‌زمان تکه‌های کدشده روی دو مسیر مجزا. |
| **--alert-telegram** | ربات تلگرام. شکل دقیق: `توکن_ربات:شناسه_چت`. مثال: `123456789:AAHxxxx:-100123`. |
| **--alert-proxy** | عبور پیام‌های هشدار تلگرام از داخل خود تونل (وقتی API تلگرام روی سرور ایران فیلتر است). |

### پروفایل‌های SBS-X (`KHAYMALI_SBSX_PROFILE`)

| پروفایل | کاربرد |
| --- | --- |
| **wisp** | پیش‌فرض متعادل برای لینک‌های بی‌سیم و اینترنت عادی |
| **stealth** | بیشترین استتار و پدینگ تصادفی در برابر DPI شدید (`DPI-RST` / `SNI-BLK`) |
| **rf** | بهینه برای تاخیر بالا و نویز رادیویی |
| **blackout** | حالت اضطراری هنگام قطع سراسری بین‌الملل |

### اینها خودکارند؛ لازم نیست فلگ جدا بزنید

| رفتار | کی |
| --- | --- |
| **پالایش زنده فیلترینگ (Censor Forensics)** | همیشه؛ تشخیص ۹ وضعیت (`CLEAN`، `DPI-RST`، `BLACKOUT`، `SNI-BLK` و …) و تغییر خودکار پروفایل دفاعی |
| **هوش مسیر و رتبه‌بندی حامل‌ها** | همیشه، مگر `KHAYMALI_PATH_INTEL=off` |
| **تطبیق سرعت/قطعی (adapt)** | همیشه، مگر `--no-adapt` |
| **Autopilot** | اگر حداقل ۲ تا `--exit` باشد، مگر `--no-autopilot` |
| **هشدار تلگرام** | هم خلاصهٔ دوره‌ای (~۲ ساعته) و هم هشدار فوری به محض تشخیص یا رفع فیلترینگ |

---

## ۸. منوی حرفه‌ای، داشبورد زنده (TUI) و Linux Tunnel Manager (LTM)

نسخه جدید سه ابزار تعاملی یکپارچه دارد:

### الف) منوی مدیریت قاب‌دار (`khaymali-manager`)

```bash
khaymali-manager
```

- **چیدمان دوپنله با کادر دوخطی:** در پنجره‌های عریض ترمینال، منوی گزینه‌ها در سمت چپ و وضعیت زنده پالایش فیلترینگ، آمار `SBS-X RS-FEC`، ترافیک و ماتریس حامل‌ها در سمت راست کنار هم نمایش داده می‌شوند.
- **دستورهای مستقیم بدون ورود به منو:**
  - `khaymali-manager catalog` — نمایش کاتالوگ کامل بیش از ۳۰ پروتکل Direct، Reverse و LTM
  - `khaymali-manager censor` — گزارش زنده وضعیت فیلترینگ و SBS-X (بدون نیاز به `socat`)
  - `khaymali-manager ltm` — مدیریت مستقیم تونل‌های کرنل لینوکس و Khaymali Light
  - `khaymali-manager sbsx` — تنظیم سریع پروفایل‌ها و مسیرهای SBS-X

### ب) داشبورد گرافیکی ترمینال (`khaymali-tui`)

```bash
khaymali-tui
# یا باز کردن مستقیم تب پالایش فیلترینگ یا کاتالوگ:
khaymali-tui --tab forensics
khaymali-tui --tab catalog
```

دارای ۶ تب زنده (`NODES`، `CONN TEST`، `TUNNELS`، `FORWARDS`، `FORENSICS`، `CATALOG`) با نمودار میله‌ای لحظه‌ای ترافیک رفت‌وبرگشت و رتبه‌بندی حامل‌ها.

### ج) Linux Tunnel Manager (LTM — تونل‌های کلاسیک کرنل + Khaymali Light)

ماژول **LTM** مستقیماً در هسته خایمالی و گزینه `8` منوی `khaymali-manager` ادغام شده است و این پروتکل‌ها را می‌سازد و پس از ریبوت بازیابی می‌کند:

- **Khaymali Light (`kmlight`):** تونل L3 رمزنگاری‌شدهٔ سریع روی UDP (پورت پیش‌فرض `2096`)
- **لایه ۳ کرنل:** `GRE`، `IPIP`، `SIT (6in4)`، `WireGuard`
- **لایه ۲ کرنل:** `GRETAP`، `VXLAN`، `GENEVE`، `L2TPv3`
- **ابزارهای جانبی LTM:** اعمال صف ترافیک بدون بافربلوت (`khaymali tunnels-qos --dev kmlight0 --profile cake`) و تست سرعت بین دو سر تونل (`khaymali tunnels-bench`).

---

## ۹. اجرا در پس‌زمینه بعد از ریبوت (systemd)

ساده‌ترین راه، اجرای `khaymali-manager` و انتخاب گزینه **Setup Wizard** است که فایل‌های سرویس، کلیدها و تایمر ضدِاختلاف ساعت را خودش می‌سازد.

اگر دستی می‌سازید:

### Exit — `/etc/khaymali/exit.env`

```bash
sudo tee /etc/khaymali/exit.env >/dev/null <<'EOF'
KHAYMALI_KEY=EXIT_PRIVATE_64_HEX
KHAYMALI_CAMO_SECRET=CAMO_SECRET_HEX
EOF
sudo chmod 600 /etc/khaymali/exit.env
```

```bash
sudo tee /etc/systemd/system/khaymali-exit.service >/dev/null <<'EOF'
[Unit]
Description=Khaymali Exit
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
EnvironmentFile=/etc/khaymali/exit.env
ExecStart=/usr/local/bin/khaymali exit --listen 0.0.0.0:443 --sbsx-listen 0.0.0.0:4443 --allow ENTRY_PUBLIC_64_HEX --camo-fallback example.com:443
Restart=on-failure
RestartSec=3
LimitNOFILE=65535

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable --now khaymali-exit
sudo systemctl status khaymali-exit --no-pager
```

### Entry — `/etc/khaymali/entry.env`

```bash
sudo tee /etc/khaymali/entry.env >/dev/null <<'EOF'
KHAYMALI_KEY=ENTRY_PRIVATE_64_HEX
KHAYMALI_CAMO_SECRET=CAMO_SECRET_HEX
EOF
sudo chmod 600 /etc/khaymali/entry.env
```

```bash
sudo tee /etc/systemd/system/khaymali-entry.service >/dev/null <<'EOF'
[Unit]
Description=Khaymali Entry
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
EnvironmentFile=/etc/khaymali/entry.env
ExecStart=/usr/local/bin/khaymali entry \
  --exit-pub EXIT_PUBLIC_64_HEX \
  --socks 127.0.0.1:1080 \
  --pool 16 \
  --exit sbsx://203.0.113.10:4443 \
  --exit 203.0.113.10:443 \
  --camo-sni example.com \
  --alert-telegram 123456:TOKENPART:CHATID \
  --alert-proxy socks5h://127.0.0.1:1080 \
  --control /run/khaymali/entry.sock
Restart=on-failure
RestartSec=3
LimitNOFILE=65535

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable --now khaymali-entry
```

---

## ۱۰. وصل کردن لپ‌تاپ و گوشی

SOCKS روی `127.0.0.1` سرور ایران است. از خانه مستقیم به آن نمی‌رسید. دو راه امن:

### الف) تونل SSH (ساده‌ترین برای مبتدی)

روی لپ‌تاپ:

```bash
ssh -N -L 1080:127.0.0.1:1080 root@IP_SERVER_IRAN
```

| بخش | معنی |
| --- | --- |
| **-N** | فقط تونل، شل باز نکن. |
| **-L 1080:127.0.0.1:1080** | پورت ۱۰۸۰ لپ‌تاپ را ببر به پورت ۱۰۸۰ خود سرور ایران. |
| **این پنجره را نبندید** | تا وقتی باز است پروکسی زنده است. |

بعد در فایرفاکس: `Settings → Network → SOCKS Host 127.0.0.1` پورت `1080`، نوع `SOCKS5`، و **Proxy DNS** روشن.
تلگرام دسکتاپ: `Settings → Advanced → Connection type → SOCKS5 → 127.0.0.1` و `1080`.

### ب) فوروارد پورت

اگر بخواهید یک سرویس مشخص (مثلاً پنل) از بیرون در دسترس باشد، روی Entry:

```bash
--forward "2087@name=panel,target=127.0.0.1:443"
```

کاربر به آی‌پی ایران و پورت `2087` وصل می‌شود و ترافیک از تونل به `127.0.0.1:443` روی Exit می‌رود. این را فقط برای چیزی که واقعاً لازم است باز کنید.

---

## ۱۱. برنامه چطور «بهترین» را انتخاب می‌کند؟

1. هر اتصال واقعی (موفق یا ناموفق) یک نمونه به هوش و `TransportRank` می‌دهد: تأخیر، قطعی، سرعت.
2. موتور `Censor Forensics` الگوی شبکه را لحظه‌ای تحلیل می‌کند و در صورت مشاهده `DPI-RST` یا پکت‌لاس بالا، پروفایل `SBS-X` و اولویت حامل‌ها را به‌صورت خودکار تغییر می‌دهد.
3. هر ~۹۰ ثانیه بهینه‌ساز نرم بهترین آدرس را `preferred` می‌کند (فقط برای اتصال‌های جدید؛ استریم باز قطع نمی‌شود).
4. اگر داده حرکت نکند ولی کاربر هنوز وصل باشد، نگهبان متوجه می‌شود مسیر خارج مرده است، قفل مسیر فعلی را آزاد می‌کند و مسیر سالم بعدی را جایگزین می‌کند.
5. با `Ed25519 (kb2)` می‌توانید لیست خروج‌های امضاشده را در شرایط اضطراری از کانال‌های امن (فایل، DNS TXT یا HTTP) بدون خطر دستکاری منتشر کنید.

دیدن حامل‌های شناخته‌شده:

```bash
khaymali transports
```

---

## ۱۲. وقتی خراب شد — به همین ترتیب بروید

| علامت | کار |
| --- | --- |
| **command not found** | نصب نشده یا PATH نیست. بخش ۳. |
| **need at least one --allow** | روی Exit کلید عمومی Entry را نداده‌اید. |
| **missing --key** | نه فلگ `--key` هست نه `KHAYMALI_KEY`. |
| **وصل نمی‌شود، ساعت** | `timedatectl` روی هر دو سرور (یا گزینه `Fix Clock / ktime` در منیجر). |
| **پورت بسته** | از ایران: `nc -vz IP_EXIT 443`. اگر timeout است فایروال خارج یا فیلتر TCP است؛ از `sbsx://` روی پورت UDP استفاده کنید. |
| **curl آی‌پی ایران را نشان می‌دهد** | پروکسی را نگرفته. `socks5h` و پورت `1080` را چک کنید. |
| **تلگرام ساکت است** | به ربات پیام داده‌اید؟ چت‌آیدی درست است؟ در ایران `--alert-proxy socks5h://127.0.0.1:1080` را گذاشته‌اید؟ |

گزارش زنده بدون نیاز به `socat`:

```bash
khaymali-manager censor
journalctl -u khaymali-entry -n 100 --no-pager
```

---

## ۱۳. کارهایی که نکنید

- کلید خصوصی را در گیت، تلگرام عمومی، یا اسکرین‌شات نگذارید.
- SOCKS را روی `0.0.0.0` باز نکنید مگر دقیقاً بدانید فایروال جلوِ آن است. پیش‌فرض `127.0.0.1` درست است.
- `--allow-private` را بی‌دلیل نزنید. این اجازه می‌دهد تونل به آدرس‌های داخلی شبکهٔ Exit برسد.
- حالت `KHAYMALI_NLP_MODE=active` را همان روز اول نگذارید. پیش‌فرض `shadow` فقط پیشنهاد می‌دهد و تونل را عوض نمی‌کند.
- Bridge را وسط راه اضافه نکنید مگر مسیر مستقیم واقعاً مرده باشد.

---

## ۱۴. Bridge (فقط اگر مستقیم نشد)

```bash
sudo khaymali bridge \
  --key "BRIDGE_PRIVATE" \
  --entry "IP_IRAN:4444" \
  --entry-pub "ENTRY_PUBLIC" \
  --exit "IP_KHAREJ:443" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-sni "example.com"
```

Bridge متن ترافیک را نمی‌بیند. فقط فوروارد می‌کند. روی Entry باید `--bridge-listen` و `--allow-bridge` کلید عمومی Bridge باشد.

---

## ۱۵. ساخت از سورس و تست

```bash
cargo build --release --locked --features full
bash scripts/verify_build_and_tests.sh
```

---

## English (short)

**Khaymali v0.40.0 (Vanguard Wave)** is an open-source (MIT) pure-Rust censorship-circumvention & kernel tunneling suite: **Entry** (censored side) ↔ optional **Bridge** ↔ **Exit** (free internet), powered by `Noise_IK`, **ZALZAL** (`GF(256)` multi-lane RLNC + entropy-exempt cloak), **SHABNAM** (0-RTT stateless asymmetric QUIC/RTP/DNS cloak), **SANGAR** (anti-guillotine TCP-443 Chrome 131+ Web-Markov baton relay), **SBS-X** (`GF(2^8)` Cauchy RS-FEC), **Vanguard 6-Regime FSM + 6D Contextual Learner**, **Sentinel Wave** (Burn-Clock, Thrash-Guard, Brownout, Entropy-Guard), and the core-integrated **Linux Tunnel Manager (LTM)**.

1. **Install:** `bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/khaymali/main/install.sh)`
2. **Generate keys on each host:** `khaymali keygen` → keep `private`, copy `public` to the peer.
3. **Exit:** `khaymali exit --listen 0.0.0.0:443 --sbsx-listen 0.0.0.0:4443 --key EXIT_PRIVATE --allow ENTRY_PUBLIC --camo-secret SECRET --camo-fallback example.com:443`
4. **Entry:** `khaymali entry --key ENTRY_PRIVATE --exit-pub EXIT_PUBLIC --exit sbsx://EXIT_IP:4443 --exit EXIT_IP:443 --camo-secret SECRET --camo-sni example.com --socks 127.0.0.1:1080`
5. **Interactive UI & Dashboard:** run `khaymali-manager` (double-framed dual-panel CLI) or `khaymali-tui` (live terminal dashboard).
6. **Verify:** `curl -sS -x socks5h://127.0.0.1:1080 https://ifconfig.me` should print the Exit IP.

- **Telegram Channel:** [https://t.me/nullroutedev](https://t.me/nullroutedev)
- **Docs:** [docs/SPEC.md](docs/SPEC.md) · [docs/SBSX_PROTOCOL_FA.md](docs/SBSX_PROTOCOL_FA.md) · **Security:** [SECURITY.md](SECURITY.md)

---

## v0.40.0 — موج پیشتاز (Vanguard Wave: ZALZAL · SHABNAM · SANGAR · Regime FSM)

نسخهٔ **0.40.0** علاوه بر بازبینی و مقاوم‌سازی کامل پروتکل‌های قبلی (حذف نشتی DPI در WebSocket/WSS، ارتقای اثرانگشت `Camo` به **Chrome 131+ PQ `X25519MLKEM768` + `ALPS 0x44cd`**، رمزنگاری کامل `TeleportSyncFrame v2` در `Simorgh`، تصادفی‌سازی هدرهای `Sarab` + حالت `DTLS 1.3`، دیال موازی و پدینگ پویا در `Ktunnel`، و پیشوند ضد-آنتروپی اختیاری در `SBS-X`)، سه پروتکل اختصاصی جدید و هستهٔ هوش ارتقایافته را اضافه می‌کند:

- **ZALZAL (`zalzal://P1:PORT+P2:PORT` · `--zalzal-listen`):** پخش شردهای سیستماتیک + کدشدهٔ `GF(256)` RLNC روی چند مسیر همزمان با پوشش پیش‌فرض ضد-آنتروپی (`KHAYMALI_ZALZAL_CLOAK`).
- **SHABNAM (`shabnam://IP:PORT?cloak=quic|rtp|dns` · `--shabnam-listen`):** تانل بی‌هندشیک `0-RTT` با کلید ۳۰ ثانیه‌ای، سکوت مطلق در برابر پروب فعال و بلیت بازگشت نامتقارن (`&ret=IP:PORT`).
- **SARAB (`sarab://UP:PORT[+DOWN:PORT]` · `--sarab-listen`) — v0.41:** کریر UDP با چرخش پوشش QUIC/STUN/DTLS در هر بسته، کلید مستقل برای هر جهت، مسیر جداشدهٔ uplink/downlink (بستهٔ pilot) و chaff. مشخصات: `docs/SARAB_BADSABA_FA.md`.
- **BADSABA (`badsaba://TARGET:53/ZONE` · `--badsaba-listen --badsaba-zone`) — v0.41:** کریر آخرین‌راه‌حل شبیه DNS-TXT (مستقیم یا از طریق resolver)؛ کم‌سرعت ولی در بدترین شرایط. ⚠️ نسخهٔ 0.41 کامپایل نشده؛ قبل از استفاده `cargo test --locked --lib` را اجرا کنید.
- **SANGAR (`sangar://IP:PORT` · `--sangar-listen`):** تانل TCP-443 مقاوم در برابر گیوتین جریان و تحلیل ML با شکل‌دهندهٔ مارکوف ۳حالتهٔ وب و چرخش باتون رمزنگاری‌شده.
- **هستهٔ هوش Vanguard (`khaymali vanguard` · گزینهٔ ۲۰ در `khaymali menu`):** ماشین حالت ۶گانهٔ رژیم سانسور (`Normal`, `BurstLoss`, `UdpThrottle`, `FlowGuillotine`, `EntropyOrProbeWall`, `NearBlackout`)، یادگیرندهٔ زمینه‌ای ۶بعدی با فراموشی نمایی (`γ=0.96`) و قفل خودکار حافظه در بلک‌اوت.
- **مستند کامل و تغییرات:** [IDEAS_v0.40_FA.md](IDEAS_v0.40_FA.md) · [CHANGELOG.md](CHANGELOG.md) · بیلد و **۶۱۳ تست خودکار** روی Ubuntu 24.04 (Rust 1.85+) با ۰ خطا تأیید شده‌اند.
