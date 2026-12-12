نسخهٔ سورس این راهنما: **0.45.0 (Complete Rebranding + Full Connection Test + Autopilot)** · مجوز: **MIT** · کانال تلگرام: [t.me/nullroutedev](https://t.me/nullroutedev)

این فایل برای کسی نوشته شده که هیچ چیز از تانل، لینوکس و فیلترینگ بلد نیست. هر دستور را خط به خط توضیح می‌دهد. اگر فقط همین را بخوانید و دستورها را کپی کنید، تانل بالا می‌آید.

* **English (short):** [Jump to English](#english-short)
* **مشخصات فنی:** [docs/SPEC.md](docs/SPEC.md)
* **مستندات SARAB و BADSABA (v0.41):** [docs/SARAB_BADSABA_FA.md](docs/SARAB_BADSABA_FA.md)
* **گزارش ممیزی نسخه v0.41:** [docs/AUDIT_v0.41_FA.md](docs/AUDIT_v0.41_FA.md)
* **پروتکل رادیویی و ضدسانسور SBS-X:** [docs/SBSX_PROTOCOL_FA.md](docs/SBSX_PROTOCOL_FA.md)
* **معرفی پروتکل‌ها و هستهٔ هوش Vanguard:** [IDEAS_v0.40_FA.md](IDEAS_v0.40_FA.md)
* **تنظیمات پیشرفته:** [docs/ADVANCED-FA.md](docs/ADVANCED-FA.md)
* **وضعیت بیلد و ریلیز:** [RELEASE_STATUS.txt](RELEASE_STATUS.txt)
* **امنیت:** [SECURITY.md](SECURITY.md)
* **تغییرات نسخه‌ها:** [CHANGELOG.md](CHANGELOG.md)
* **کانال رسمی تلگرام:** https://t.me/nullroutedev

---

## ۰. در یک جمله چیست؟

پیوند یک تونل رمزنگاری‌شدهٔ خالص (بدون وب‌پنل اضافه) با هستهٔ Rust است. یک برنامه روی سرور خارج (اینترنت آزاد) و یک برنامه روی سرور ایران (یا هر جا که فیلتر است) اجرا می‌شود. ترافیک شما از ایران به خارج می‌رود، آنجا رمزگشایی می‌شود و به مقصد واقعی (سایت، تلگرام، …) می‌رسد.

شما دو سرور لینوکس لازم دارید. گوشی یا لپ‌تاپ فقط به سرور ایران وصل می‌شود.

```text
گوشی / لپ‌تاپ
      │  SOCKS روی 127.0.0.1:1080  یا  پورت فوروارد
      ▼
سرور ایران   =  Entry     (ورودی)
      │  تونل رمزشده Noise_IK  (BADSABA / SARAB / ZALZAL / SHABNAM / SANGAR / SBS-X / Auto / WSS / LTM)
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
| :--- | :--- |
| **Entry** | برنامه روی سرور ایران. کاربر به این وصل می‌شود. |
| **Exit** | برنامه روی سرور خارج. ترافیک را به اینترنت آزاد می‌فرستد. |
| **کلید خصوصی** | رمز شما. مثل پسورد. هرگز برای کسی نفرستید. ۶۴ حرف هگز است. |
| **کلید عمومی** | قفلِ جفتِ همان کلید. فرستادنش امن است. باز هم ۶۴ حرف هگز. |
| **`--allow`** | روی Exit می‌گوید: فقط این کلید عمومی Entry حق ورود دارد. |
| **`--exit-pub`** | روی Entry می‌گوید: فقط به این کلید عمومی Exit وصل شو. |
| **حامل / carrier** | شکل ظاهری تونل روی سیم: `badsaba`، `sarab`، `zalzal`، `shabnam`، `sangar`، `sbsx`، `auto`، `wss`، `ktunnel`، `udp`، `tcp+camo`، `spoof-wg` و … |
| **BADSABA (`badsaba://`)** | پروتکل بقای جنگی مبتنی بر **DNS TXT باینری واقعی (RFC 1035)**؛ در شرایط `NearBlackout` و `InternationalBlackout` به‌طور خودکار در اولویت اول قرار می‌گیرد. |
| **SARAB (`sarab://`)** | کریر UDP ضد-DPI با چرخش پوشش QUIC / STUN / DTLS 1.3 در هر بسته، کلید مستقل رفت‌وبرگشت، مسیر جداشدهٔ uplink/downlink و پوشش chaff. |
| **ZALZAL (`zalzal://`)** | پروتکل چندمسیره با کدینگ شبکهٔ GF(256) RLNC و پوشش ضد-آنتروپی (`entropy_guard`)؛ دریافت هر K تکه از هر ترکیبی از مسیرها جریان را با 0-RTT بازسازی می‌کند. |
| **SHABNAM (`shabnam://`)** | پروتکل بی‌هندشیک 0-RTT و نامتقارن با ۳ پوشش بومی (`quic` / `rtp` / `dns`)، کلید چرخشی ۳۰ ثانیه‌ای، بلیت بازگشت رمزنگاری‌شده (`ReturnTicket`) و سکوت مطلق در برابر پروب فعال. |
| **SANGAR (`sangar://`)** | پروتکل TCP-443 ضدگیوتین جریان (مخصوص قطع کامل UDP) با اثرانگشت Chrome 131+، شکل‌دهندهٔ مارکوف ۳حالتهٔ وب و چرخش باتون رمزنگاری‌شده همگام با Burn-Clock. |
| **SBS-X** | حامل ویژهٔ محیط‌های بسیار خصمانه و رادیویی با کد تصحیح خطای Cauchy RS-FEC، بسته‌بندی بدون اثرانگشت و ارسال هم‌زمان روی دو مسیر (`P1+P2`). |
| **Full Matrix (`pair-test`)** | تست زنده و دوطرفهٔ **هر ۲۳ پروتکل** (روزمره، ضد-DPI و جنگی/DNS) بین سرور ایران و خارج همراه با تست سرعت و تشخیص سیاه‌چالهٔ PMTU. |
| **Auto-Optimize (`auto-probe`)** | تست زندهٔ **تمام ۱۳ متد واقعی Exit** با هندشیک `Noise_IK`، انتخاب بهترین مسیر اصلی + بکاپ از خانوادهٔ متفاوت (Orthogonal Failover)، آموزش خودکار هوش و ارسال گزارش تلگرام. |
| **Replay Guard** | ماژول مستقل ضد-Replay در هسته برای مسدود کردن حملات بازپخش بسته‌ها روی سیم. |
| **Camo** | تونل را شبیه ترافیک TLS یک سایت معمولی نشان می‌دهد تا کمتر فیلتر شود. |
| **Censor Forensics** | موتور تشخیص الگوی فیلترینگ (مثل `DPI-RST`، `NearBlackout` و `InternationalBlackout`) که به‌صورت خودکار پروفایل دفاعی را عوض می‌کند و به تلگرام هشدار می‌دهد. |
| **LTM (Linux Tunnel Manager)** | ماژول داخلی تونل‌های کرنل لینوکس (GRE، IPIP، GRETAP، VXLAN، GENEVE، SIT، L2TPv3، WireGuard) و Peyvand Light. |
| **SOCKS5** | یک نوع پروکسی. مرورگر یا تلگرام به `127.0.0.1:1080` وصل می‌شود. |
| **Autopilot v5** | در صورت قطعی یا خفگی مسیر، تا ۸ تلاش متوالی (`MAX_TRIES=8`) بین تمام متدهای استخر جابه‌جا می‌شود، هر ۵ دقیقه مسیرهای رزرو را پایش می‌کند و در بلک‌اوت سراغ DNS (`badsaba`) می‌رود. |
| **هوش / Intelligence** | کیفیت مسیر را لحظه‌ای می‌سنجد و با حافظهٔ ماندگار (`bandit.state`، `autopilot.state`، `Vanguard Brain`) بهترین حامل را رتبه‌بندی می‌کند. |
| **systemd** | سرویسی که بعد از ریبوت سرور، برنامه را دوباره بالا می‌آورد. |
| **هگز** | عدد فقط با `0-9` و `a-f`. کلید پیوند ۶۴ کاراکتر است. |

---

## ۲. قبل از هر کار این را بدانید

* سیستم‌عامل هر دو سرور باید لینوکس باشد (Ubuntu 22.04 یا 24.04 راحت‌تر است). ویندوز سرور نه.
* پردازنده `amd64` یا `arm64`.
* روی هر دو سرور باید `root` باشید (`sudo -i`).
* ساعت دو سرور نباید بیشتر از حدود ۲ دقیقه اختلاف داشته باشد. اگر اختلاف زیاد باشد اتصال رد می‌شود.
* پورت Exit (مثلاً 443 یا 4443 UDP/TCP و برای BADSABA پورت 53 UDP) باید از ایران به خارج باز باشد.
* کلید خصوصی را در چت، اسکرین‌شات یا گیت‌هاب نگذارید.
* حداقل سخت‌افزار: یک VPS کوچک خارج + یک VPS ایران. هر کدام ۱ هسته و ۵۱۲ مگابایت رم برای تست کافی است.

---

## ۳. نصب برنامه (روی هر دو سرور)

با `root` این یک خط را بزنید. اسکریپت، باینری و منوهای `peyvand-manager` و `peyvand-tui` را در `/usr/local/bin/` می‌گذارد:

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/peyvand/main/install.sh)
```

اگر اینترنت گیت‌هاب فیلتر است و فایل زیپ سورس را خودتان روی سرور آپلود کرده‌اید:

```bash
sudo apt update
sudo apt install -y curl ca-certificates build-essential pkg-config unzip python3
# اگر Rust 1.85+ ندارید: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
unzip -q peyvand-main.zip
cd peyvand-main
cargo build --release --locked --features full
sudo install -m 0755 target/release/peyvand /usr/local/bin/peyvand
sudo install -m 0755 scripts/peyvand-manager /usr/local/bin/peyvand-manager
sudo install -m 0755 scripts/peyvand-tui /usr/local/bin/peyvand-tui
```

چک کنید نصب شده:

```bash
peyvand version
```

باید شماره نسخه (مثلاً `peyvand 0.41.1`) را ببینید، نه `command not found`.

اختیاری (تنظیم هسته برای سرعت بیشتر، BBR و بافر):

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/peyvand/main/install.sh) --tune
```

برگرداندن همان تنظیم:

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/peyvand/main/install.sh) --revert-tune
```

---

## ۴. ساخت کلید — خط به خط

> **راه سریع‌تر در v0.45.0:** اگر نمی‌خواهید دستی کلید و سرویس بسازید، مستقیم `peyvand-manager` را اجرا کنید و از گزینه **1) Setup Wizard** (ستاپ تمام‌خودکار با تست زندهٔ تمام روش‌ها) یا گزینه **3) 2-Server Conn Test → 1-Click Auto-Setup** استفاده کنید.

برای ساخت دستی روی هر سرور جدا یک جفت کلید بسازید (کلید Exit و کلید Entry یکی نیستند):

```bash
peyvand keygen
```

خروجی شبیه این است (اعداد شما فرق دارد):

```text
private:    aaaa....64 hex....
public:     bbbb....64 hex....
ui-tag:     ....
check-code: ....
sha256:     ....
```

| خط | چه کار کنید |
| :--- | :--- |
| `private` | فقط روی همان سرور بماند. این `--key` است. |
| `public` | این را به سرور مقابل می‌دهید. |
| `ui-tag` و `check-code` | برای چک چشمی در منو. برای بالا آمدن تونل لازم نیست. |
| `sha256` | اثرانگشت کلید عمومی. اگر شک دارید کلید درست را فرستاده‌اید، این را مقایسه کنید. |

یک راز جدا برای استتار (Camo) و رمزنگاری SBS-X. یک بار بسازید و همان رشته را هم روی Exit و هم روی Entry بگذارید:

```bash
peyvand secret
```

پوشهٔ امن:

```bash
sudo mkdir -p /etc/peyvand /var/lib/peyvand
sudo chmod 700 /etc/peyvand /var/lib/peyvand
```

---

## ۵. سرور خارج (Exit) — ساده‌ترین حالت

فرض: آی‌پی عمومی خارج `203.0.113.10` است. پورت `4440`. کلید خصوصی Exit را `EXIT_PRIVATE` و کلید عمومی Entry را `ENTRY_PUBLIC` گذاشته‌ایم.

### ۵.۱ معنی هر فلگ

```bash
sudo peyvand exit \
  --listen 0.0.0.0:4440 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC"
```

| خط | معنی |
| :--- | :--- |
| `sudo` | با دسترسی ریشه، چون پورت و سرویس سیستم می‌خواهد. |
| `peyvand exit` | «من خروجی هستم.» |
| `--listen 0.0.0.0:4440` | روی همه کارت‌شبکه‌ها، پورت ۴۴۴۰ گوش بده. `0.0.0.0` یعنی از اینترنت هم قبول کن. |
| `--key "..."` | کلید خصوصی خود Exit. ۶۴ هگز. |
| `--allow "..."` | کلید عمومی Entry. بدون این، برنامه اصلاً بالا نمی‌آید (`need at least one --allow`). |

می‌توانید به‌جای `--key` متغیر محیطی بگذارید:

```bash
export PEYVAND_KEY="EXIT_PRIVATE"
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

### ۵.۲ Camo + SBS-X روی Exit (پیشنهاد ویژه برای ایران)

```bash
sudo peyvand exit \
  --listen 0.0.0.0:443 \
  --sbsx-listen 0.0.0.0:4443 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-fallback "example.com:443"
```

| فلگ اضافه | معنی |
| :--- | :--- |
| پورت `443` | پورت استاندارد HTTPS. فیلتر کمتر به آن گیر می‌دهد، ولی باید روی سرور آزاد باشد. |
| `--sbsx-listen 0.0.0.0:4443` | شنود پروتکل رادیویی/ضدسانسور SBS-X روی UDP پورت ۴۴۴۳. |
| `--camo-secret` | همان خروجی `peyvand secret`. |
| `--camo-fallback` | میزبان:پورت یک سایت واقعی. کلاینت‌های ناشناس به آنجا می‌روند. |

---

## ۶. سرور ایران (Entry) — ساده‌ترین حالت

SOCKS فقط روی خود سرور ایران باز می‌شود (`127.0.0.1`). یعنی از اینترنت کسی مستقیم به پروکسی شما وصل نمی‌شود.

```bash
sudo peyvand entry \
  --key "ENTRY_PRIVATE" \
  --exit-pub "EXIT_PUBLIC" \
  --exit "203.0.113.10:4440" \
  --socks "127.0.0.1:1080"
```

اگر Camo و SBS-X روی Exit روشن است:

```bash
sudo peyvand entry \
  --key "ENTRY_PRIVATE" \
  --exit-pub "EXIT_PUBLIC" \
  --exit "sbsx://203.0.113.10:4443" \
  --exit "203.0.113.10:443" \
  --socks "127.0.0.1:1080" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-sni "example.com"
```

### تست خیلی کوچک

روی سرور ایران:

```bash
curl -sS --max-time 20 -x socks5h://127.0.0.1:1080 https://ifconfig.me
```

اگر آی‌پی چاپ‌شده همان آی‌پی سرور خارج باشد، تونل کار می‌کند. `socks5h` یعنی اسم دامنه هم از تونل رد شود تا DNS لو نرود.

---

## ۷. چند مسیر هم‌زمان + بقای DNS + تست تمام‌ماتریس و بهینه‌سازی خودکار (v0.41.1)

با دو یا بیشتر `--exit`، اتوپایلت v5 و رتبه‌بندی زنده (`TransportRank`) به‌صورت خودکار فعال می‌شوند. در نسخه `v0.41.1` می‌توانید لیسنرهای `sarab` و `badsaba` (بقای DNS در بلک‌اوت) را هم هم‌زمان روشن کنید:

### روی Exit:

```bash
sudo peyvand exit \
  --listen 0.0.0.0:443 \
  --sbsx-listen 0.0.0.0:4443 \
  --sarab-listen 0.0.0.0:4445 \
  --badsaba-listen 0.0.0.0:53 \
  --badsaba-zone "t.example.com" \
  --udp-listen 0.0.0.0:4440 \
  --ktunnel-listen 0.0.0.0:4441 \
  --wss-listen 0.0.0.0:8444 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-fallback "example.com:443"
```

| فلگ listen | حامل |
| :--- | :--- |
| `--listen` | TCP (و اگر camo باشد، TCP استتارشده) |
| `--sbsx-listen` | SBS-X (رادیویی / ضدسانسور با Cauchy RS-FEC و صفر اثرانگشت) |
| `--sarab-listen` | SARAB (UDP با چرخش پوشش QUIC/STUN/DTLS 1.3 در هر بسته و chaff) |
| `--badsaba-listen` | BADSABA (بقای جنگی DNS TXT باینری واقعی RFC 1035 روی پورت ۵۳) |
| `--udp-listen` | UDP با بازیابی بسته |
| `--ktunnel-listen` | Ktunnel چندجریانی |
| `--wss-listen` | WebSocket روی TLS |

### روی Entry (با هشدارهای دو‌زبانهٔ تلگرام):

```bash
sudo peyvand entry \
  --key "ENTRY_PRIVATE" \
  --exit-pub "EXIT_PUBLIC" \
  --socks "127.0.0.1:1080" \
  --pool 16 \
  --exit "sbsx://203.0.113.10:4443" \
  --exit "sarab://203.0.113.10:4445" \
  --exit "203.0.113.10:443" \
  --exit "udp://203.0.113.10:4440" \
  --exit "ktunnel://203.0.113.10:4441" \
  --exit "wss://203.0.113.10:8444" \
  --exit "badsaba://203.0.113.10:53/t.example.com" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-sni "example.com" \
  --alert-telegram "123456:ABCDEF:CHAT_ID" \
  --alert-proxy "socks5h://127.0.0.1:1080"
```

### تست دوطرفهٔ تمام‌ماتریس ۲۳ پروتکل (`pair-test`) و بهینه‌سازی خودکار (`auto-optimize`)

در `v0.41.1` دیگر نیازی به حدس زدن پروتکل سالم نیست:

1. **تست تمام ۲۳ پروتکل بین دو سرور:**
   * روی سرور خارج در `peyvand-manager` وارد گزینه **3) 2-Server Conn Test → 1) Start Responder** شوید تا یک لینک تک‌خطی بگیرید.
   * روی سرور ایران وارد **3) 2-Server Conn Test** شوید و یکی از حالت‌های **Full Matrix (All registered)**، **Wartime / DNS Sweep** یا **Quick Matrix Check** را بزنید.
   * تمام ۲۳ پروتکل روزمره، ضد-DPI و جنگی/DNS (شامل DNS TXT واقعی RFC 1035) به همراه سرعت و **PMTU Blackhole** تست و در Scoreboard رتبه‌بندی می‌شوند.
2. **بهینه‌سازی خودکار زنده (`Auto-Optimize Entry`):**
   * با اجرای `peyvand-manager auto-optimize` (یا گزینه **7** در منوی Conn Test)، سرور ایران تمام **۱۳ متد واقعی Exit** را با هندشیک زندهٔ `Noise_IK` تست می‌کند، سریع‌ترین مسیر اصلی + یک بکاپ از **خانوادهٔ متفاوت** (Orthogonal Failover) را انتخاب می‌کند، تمام مسیرهای سالم را در استخر پایش اتوپایلت نگه می‌دارد، حافظهٔ هوش را Seed می‌کند و گزارش را به تلگرام می‌فرستد.

### پروفایل‌های SBS-X (`PEYVAND_SBSX_PROFILE`)

| پروفایل | کاربرد |
| :--- | :--- |
| `wisp` | پیش‌فرض متعادل برای لینک‌های بی‌سیم و اینترنت عادی |
| `stealth` | بیشترین استتار و پدینگ تصادفی در برابر DPI شدید (`DPI-RST` / `SNI-BLK`) |
| `rf` | بهینه برای تاخیر بالا و نویز رادیویی |
| `blackout` | حالت اضطراری هنگام قطع سراسری بین‌الملل |

### اینها خودکارند؛ لازم نیست فلگ جدا بزنید

| رفتار | کی |
| :--- | :--- |
| **پالایش زنده فیلترینگ (Censor Forensics)** | همیشه؛ تشخیص وضعیت‌های `CLEAN`، `DPI-RST`، `NearBlackout`، `InternationalBlackout` و تغییر خودکار پروفایل دفاعی |
| **بقای خودکار DNS در بلک‌اوت** | در `NearBlackout` و `InternationalBlackout`، مسیر `badsaba://` به‌طور خودکار در اولویت اول قرار می‌گیرد |
| **هوش مسیر با حافظهٔ ماندگار** | همیشه (`bandit.state` + `autopilot.state` + Vanguard Brain)، مگر `PEYVAND_PATH_INTEL=off` |
| **تطبیق سرعت/قطعی (adapt)** | همیشه، مگر `--no-adapt` |
| **Autopilot v5** | اگر حداقل ۲ تا `--exit` باشد؛ `MAX_TRIES=8` و پایش ۵ دقیقه‌ای تمام متدهای رزرو، مگر `--no-autopilot` |
| **هشدار تلگرام** | گزارش کامل فارسی/انگلیسی هنگام سوییچ مسیر، خفگی (Brownout)، بازیابی (Recovery) و اتمام Auto-Optimize |

---

## ۸. منوی حرفه‌ای، داشبورد زنده (TUI) و Linux Tunnel Manager (LTM)

### الف) منوی مدیریت قاب‌دار (`peyvand-manager`)

```bash
peyvand-manager
```

* چیدمان دوپنله با کادر دوخطی: نمایش هم‌زمان منو و وضعیت زندهٔ فیلترینگ، آمار RS-FEC و ماتریس حامل‌ها.
* دستورهای مستقیم بدون ورود به منو:
  * `peyvand-manager auto-optimize` — تست زندهٔ تمام روش‌ها واقعی Exit، انتخاب Primary + Orthogonal Failover و آموزش هوش
  * `peyvand-manager catalog` — نمایش کاتالوگ کامل پروتکل‌های Direct، Reverse، Wave و LTM
  * `peyvand-manager censor` — گزارش زنده وضعیت فیلترینگ و SBS-X (بدون نیاز به `socat`)
  * `peyvand-manager ltm` — مدیریت مستقیم تونل‌های کرنل لینوکس و Peyvand Light
  * `peyvand-manager sbsx` — تنظیم سریع پروفایل‌ها و مسیرهای SBS-X

### ب) داشبورد گرافیکی ترمینال (`peyvand-tui`)

```bash
peyvand-tui
# یا باز کردن مستقیم تب پالایش فیلترینگ یا کاتالوگ:
peyvand-tui --tab forensics
peyvand-tui --tab catalog
```

دارای ۶ تب زنده (`NODES`، `CONN TEST`، `TUNNELS`، `FORWARDS`، `FORENSICS`، `CATALOG`) با نمودار لحظه‌ای ترافیک و رتبه‌بندی حامل‌ها.

### ج) Linux Tunnel Manager (LTM — تونل‌های کلاسیک کرنل + Peyvand Light)

ماژول LTM مستقیماً در هسته پیوند و گزینه **8** منوی `peyvand-manager` ادغام شده است:

* **Peyvand Light (`peyvand_light`):** تونل L3 رمزنگاری‌شدهٔ سریع روی UDP (پورت پیش‌فرض 2096)
* **لایه ۳ کرنل:** GRE، IPIP، SIT (6in4)، WireGuard
* **لایه ۲ کرنل:** GRETAP، VXLAN، GENEVE، L2TPv3
* **ابزارهای جانبی LTM:** صف ترافیک بدون بافربلوت (`peyvand tunnels-qos --dev peyvand_light0 --profile cake`) و تست سرعت دو سر تونل (`peyvand tunnels-bench`).

---

## ۹. اجرا در پس‌زمینه بعد از ریبوت (systemd)

ساده‌ترین راه، اجرای `peyvand-manager` و انتخاب گزینه **1) Setup Wizard** است که فایل‌های سرویس، کلیدها، تست زندهٔ تمام روش‌ها و تایمر ضدِاختلاف ساعت را خودش می‌سازد.

اگر دستی می‌سازید:

### Exit — `/etc/peyvand/exit.env`

```bash
sudo tee /etc/peyvand/exit.env >/dev/null <<'EOF'
PEYVAND_KEY=EXIT_PRIVATE_64_HEX
PEYVAND_CAMO_SECRET=CAMO_SECRET_HEX
EOF
sudo chmod 600 /etc/peyvand/exit.env

sudo tee /etc/systemd/system/peyvand-exit.service >/dev/null <<'EOF'
[Unit]
Description=Peyvand Exit
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
EnvironmentFile=/etc/peyvand/exit.env
ExecStart=/usr/local/bin/peyvand exit --listen 0.0.0.0:443 --sbsx-listen 0.0.0.0:4443 --sarab-listen 0.0.0.0:4445 --allow ENTRY_PUBLIC_64_HEX --camo-fallback example.com:443
Restart=on-failure
RestartSec=3
LimitNOFILE=65535

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable --now peyvand-exit
sudo systemctl status peyvand-exit --no-pager
```

### Entry — `/etc/peyvand/entry.env`

```bash
sudo tee /etc/peyvand/entry.env >/dev/null <<'EOF'
PEYVAND_KEY=ENTRY_PRIVATE_64_HEX
PEYVAND_CAMO_SECRET=CAMO_SECRET_HEX
EOF
sudo chmod 600 /etc/peyvand/entry.env

sudo tee /etc/systemd/system/peyvand-entry.service >/dev/null <<'EOF'
[Unit]
Description=Peyvand Entry
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
EnvironmentFile=/etc/peyvand/entry.env
ExecStart=/usr/local/bin/peyvand entry \
  --exit-pub EXIT_PUBLIC_64_HEX \
  --socks 127.0.0.1:1080 \
  --pool 16 \
  --exit sbsx://203.0.113.10:4443 \
  --exit sarab://203.0.113.10:4445 \
  --exit 203.0.113.10:443 \
  --camo-sni example.com \
  --alert-telegram 123456:TOKENPART:CHATID \
  --alert-proxy socks5h://127.0.0.1:1080 \
  --control /run/peyvand/entry.sock
Restart=on-failure
RestartSec=3
LimitNOFILE=65535

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable --now peyvand-entry
```

---

## ۱۰. وصل کردن لپ‌تاپ و گوشی

SOCKS روی `127.0.0.1` سرور ایران است. دو راه امن برای اتصال از دستگاه شخصی:

### الف) تونل SSH (ساده‌ترین برای مبتدی)

روی لپ‌تاپ:

```bash
ssh -N -L 1080:127.0.0.1:1080 root@IP_SERVER_IRAN
```

بعد در فایرفاکس: `Settings → Network → SOCKS Host 127.0.0.1` پورت `1080`، نوع `SOCKS5` و `Proxy DNS` روشن.
در تلگرام دسکتاپ: `Settings → Advanced → Connection type → SOCKS5 → 127.0.0.1` و `1080`.

### ب) فوروارد پورت

اگر بخواهید یک سرویس مشخص از بیرون در دسترس باشد، روی Entry:

```bash
--forward "2087@name=panel,target=127.0.0.1:443"
```

---

## ۱۱. برنامه چطور «بهترین» را انتخاب می‌کند؟

* هر اتصال واقعی (موفق یا ناموفق) و نتایج `auto-probe`، حافظهٔ ماندگار هوش (`bandit.state`، `autopilot.state` و `Vanguard Brain`) را آموزش می‌دهد.
* موتور `Censor Forensics` الگوی شبکه را لحظه‌ای تحلیل می‌کند و در صورت `DPI-RST`، پکت‌لاس شدید، `NearBlackout` یا `InternationalBlackout` به‌طور خودکار پروفایل دفاعی را عوض کرده و در بلک‌اوت مسیر `badsaba://` (DNS) را در اولویت قرار می‌دهد.
* اتوپایلت v5 هر ۵ دقیقه تمام مسیرهای رزرو در استخر را پایش می‌کند و هنگام خرابی یا خفگی (Brownout) تا ۸ مسیر (`MAX_TRIES=8`) را بدون نیاز به دخالت دستی امتحان و جایگزین می‌کند.
* با Ed25519 (`kb2`) می‌توانید لیست خروج‌های امضاشده را در شرایط اضطراری از فایل، DNS TXT یا HTTP منتشر کنید.

دیدن حامل‌های شناخته‌شده:

```bash
peyvand transports
```

---

## ۱۲. وقتی خراب شد — به همین ترتیب بروید

| علامت | کار |
| :--- | :--- |
| `command not found` | نصب نشده یا در PATH نیست. بخش ۳. |
| `need at least one --allow` | روی Exit کلید عمومی Entry را نداده‌اید. |
| `missing --key` | نه فلگ `--key` هست نه `PEYVAND_KEY`. |
| وصل نمی‌شود، ساعت | `timedatectl` روی هر دو سرور (یا گزینه Fix Clock در منیجر). |
| پورت بسته | از ایران: `nc -vz IP_EXIT 443`. اگر timeout است، از `sbsx://`، `sarab://` یا تست ۲۳ پروتکل (`pair-test`) استفاده کنید. |
| `curl` آی‌پی ایران را نشان می‌دهد | پروکسی را نگرفته. `socks5h` و پورت `1080` را چک کنید. |
| تلگرام ساکت است | به ربات پیام داده‌اید؟ چت‌آیدی درست است؟ در ایران `--alert-proxy socks5h://127.0.0.1:1080` را گذاشته‌اید؟ |

گزارش زنده بدون نیاز به `socat`:

```bash
peyvand-manager censor
journalctl -u peyvand-entry -n 100 --no-pager
```

---

## ۱۳. کارهایی که نکنید

* کلید خصوصی را در گیت، تلگرام عمومی یا اسکرین‌شات نگذارید.
* SOCKS را روی `0.0.0.0` باز نکنید مگر دقیقاً بدانید فایروال جلوی آن است. پیش‌فرض `127.0.0.1` امن است.
* `--allow-private` را بی‌دلیل نزنید.
* حالت `PEYVAND_NLP_MODE=active` را همان روز اول نگذارید. پیش‌فرض `shadow` فقط پیشنهاد می‌دهد.
* Bridge را وسط راه اضافه نکنید مگر مسیر مستقیم واقعاً مرده باشد.

---

## ۱۴. Bridge (فقط اگر مستقیم نشد)

```bash
sudo peyvand bridge \
  --key "BRIDGE_PRIVATE" \
  --entry "IP_IRAN:4444" \
  --entry-pub "ENTRY_PUBLIC" \
  --exit "IP_KHAREJ:443" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-sni "example.com"
```

Bridge متن ترافیک را نمی‌بیند و فقط فوروارد می‌کند. روی Entry باید `--bridge-listen` و `--allow-bridge` کلید عمومی Bridge باشد.

---

## ۱۵. ساخت از سورس و تست

```bash
cargo check --all-targets --features full
cargo test --locked --lib
cargo test --locked --test neg_security
cargo build --release --locked --features full
```

---

## English (short)

**Peyvand v0.41.1 (Mirage Wave — Auto-Optimize & Full Matrix)** is an open-source (MIT) pure-Rust censorship-circumvention & kernel tunneling suite: Entry (censored side) ↔ optional Bridge ↔ Exit (free internet), powered by `Noise_IK`, **BADSABA** (RFC 1035 binary DNS TXT wartime survival), **SARAB** (per-packet QUIC/STUN/DTLS 1.3 rotating UDP cloak), **ZALZAL** (GF(256) multi-lane RLNC + entropy-exempt cloak), **SHABNAM** (0-RTT stateless asymmetric QUIC/RTP/DNS cloak), **SANGAR** (anti-guillotine TCP-443 Chrome 131+ Web-Markov baton relay), **SBS-X** (GF(2^8) Cauchy RS-FEC), **Registered-Protocol Two-Server Matrix (`pair-test`)**, **13-Method Live Auto-Optimize (`auto-probe`)**, **Vanguard + Autopilot v5** (persistent AI seeding, 5-min spare monitoring, `MAX_TRIES=8`, blackout DNS priority), `replay_guard`, and core-integrated **Linux Tunnel Manager (LTM)**.

* **Install:** `bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/peyvand/main/install.sh)`
* **Generate keys on each host:** `peyvand keygen` → keep `private`, copy `public` to the peer.
* **Exit:** `peyvand exit --listen 0.0.0.0:443 --sbsx-listen 0.0.0.0:4443 --sarab-listen 0.0.0.0:4445 --key EXIT_PRIVATE --allow ENTRY_PUBLIC --camo-secret SECRET --camo-fallback example.com:443`
* **Entry:** `peyvand entry --key ENTRY_PRIVATE --exit-pub EXIT_PUBLIC --exit sbsx://EXIT_IP:4443 --exit sarab://EXIT_IP:4445 --exit EXIT_IP:443 --camo-secret SECRET --camo-sni example.com --socks 127.0.0.1:1080`
* **Interactive UI, Full Matrix & Auto-Optimize:** run `peyvand-manager` (or `peyvand-manager auto-optimize`) and `peyvand-tui`.
* **Verify:** `curl -sS -x socks5h://127.0.0.1:1080 https://ifconfig.me` should print the Exit IP.
* **Telegram Channel:** https://t.me/nullroutedev
* **Docs:** [docs/SPEC.md](docs/SPEC.md) · [docs/SARAB_BADSABA_FA.md](docs/SARAB_BADSABA_FA.md) · [docs/SBSX_PROTOCOL_FA.md](docs/SBSX_PROTOCOL_FA.md) · [SECURITY.md](SECURITY.md)

---

## تازه‌های نسخه v0.41.1 — موج سراب (Mirage Wave + Auto-Optimize & Full Matrix)

* **بقای جنگی DNS با `BADSABA` (`badsaba://TARGET:53/ZONE` · `--badsaba-listen` `--badsaba-zone`):** پیاده‌سازی کامل و واقعی DNS TXT باینری (RFC 1035)؛ در وضعیت‌های `NearBlackout` و `InternationalBlackout` به‌طور خودکار در اولویت اول اتوپایلت قرار می‌گیرد.
* **توسعهٔ گستردهٔ `SARAB` (`sarab://`) و ماژول مستقل `replay_guard`:** بازنویسی و بهینه‌سازی کامل سراب (چرخش پوشش QUIC/STUN/DTLS 1.3 در هر بسته، مسیر مجزای رفت‌وبرگشت و chaff) همراه با لایهٔ مستقل محافظت ضد-Replay. مستندات: [docs/SARAB_BADSABA_FA.md](docs/SARAB_BADSABA_FA.md).
* **تست دوطرفهٔ تمام‌ماتریس ۲۳ پروتکل (`pair-test`):** تست زندهٔ تمام پروتکل‌های Daily، Anti-DPI و Wartime/DNS همراه با تشخیص PMTU Blackhole در سه حالت `full`، `quick` و `wartime`.
* **ستاپ و بهینه‌سازی خودکار هوشمند (`auto-probe` / `peyvand-manager auto-optimize`):** تست زندهٔ تمام ۱۳ متد واقعی Exit با هندشیک `Noise_IK`، انتخاب بهترین Primary + بکاپ از خانوادهٔ متفاوت (Orthogonal Failover)، آموزش خودکار هوش و ارسال گزارش تلگرام.
* **هوش ماندگار و Autopilot v5:** ذخیرهٔ دائمی `bandit.state`، `autopilot.state` و Vanguard Brain، پایش ۵ دقیقه‌ای روی تمام متدهای استخر، `MAX_TRIES=8` و هشدارهای کامل فارسی/انگلیسی در تلگرام.
* **وضعیت پایداری و تست:** کامپایل و تأیید شده روی **Ubuntu 24.04** با `--features full` بدون هیچ خطا یا هشدار (`0 errors, 0 warnings`)، پاس شدن **۶۰۱ تست واحد** (`cargo test --locked --lib`) و **۲۲ تست امنیت منفی** (`neg_security`).

*(برای خلاصهٔ قابلیت‌های v0.40.0 شامل ZALZAL، SHABNAM، SANGAR و هستهٔ Vanguard، فایل [CHANGELOG.md](CHANGELOG.md) و [IDEAS_v0.40_FA.md](IDEAS_v0.40_FA.md) را ببینید.)*
---

## v0.45.0: Complete Rebranding + Full Connection Test + Autopilot

### Four novel next-gen tunneling methods

| Transport | What it is | Key hardening |
|-----------|------------|---------------|
| `sadaf://` | WebRTC-style **SRTP/DTLS-style covert tunnel**; realistic Opus RTP media frames; 20 ms pacing; valid STUN Binding Request/Success | ChaCha20-Poly1305 per-packet AEAD; per-direction keys/salts; replay window; RTP realism; session-stable SSRC; malformed-safe |
| `nafas://` | **HTTP/3-QUIC frame-paced polymorphic tunnel**; real QUIC v1 + H3; rotating Connection IDs; spin bit; adaptive FEC | TLS1.3 AEAD; replay protection; GREASE + padded frames; web-like packet sizes; pacing; FEC shield |
| `tufan://` | **Entangled multi-carrier active bonding**; shards sent concurrently on 2+ legs; in-order reassembly; duplicate suppression; one-leg kill tolerance | per-shard AEAD; per-direction seq; session + direction + seq `aad`; replay rejection; `tufan://A+B`; ordered reassembly + gap handling |
| `peygham://` | **Ultra-stealth CDN / DoH / Fragmented-H2 fallback**; realistic `POST /dns-query` + `application/dns-message` + `:status 200`; CDN `serverName`; fragmented padded DATA | per-frame AEAD; per-direction seq + replay; random session; printable first flight; `mode=doh|h2|fragment`; `sni`/`host`/`authority` |

CLI wiring: `--sadaf-listen`, `--nafas-listen`, `--tufan-listen`, `--peygham-listen`; transport schemes `sadaf://`, `nafas://`, `tufan://`, `peygham://`; `peyvand-manager`, `peyvand-tui`, `auto-probe`, Autopilot monitoring + orthogonal failover + Telegram.

### Peyvand-Gost (`peyvand-gost-relay-*`; rebranded `peyvand-gost` / `go-gost/gost` v3; MIT + attribution)

* `peyvand-gost-relay-tls`, `peyvand-gost-relay-wss`, `peyvand-gost-relay-quic`, `peyvand-gost-relay-grpc`, `peyvand-gost-relay-h2`, `peyvand-gost-relay-kcp`, `peyvand-gost-relay-obfs`
* WebSocket/TLS + multiplexed MWS; QUIC; gRPC; HTTP/2; KCP anti-loss + mux + keepalive; Obfs4-style/TLS obfuscation; **multi-hop chaining (Iran -> Bridge -> Kharej)**; high-speed TCP + UDP port forwarding.
* Services `peyvand-relay-*.service`; configs `/etc/peyvand/peyvand-relay-*.yaml`; logs `peyvand-relay-*`; binary `peyvand-gost`.
* `peyvand peyvand-gost-relay ...`, `peyvand-manager peyvand-gost-relay ...`, `scripts/peyvand-gost-install.sh`, `install.sh`, `src/engines.rs::apply_peyvand_gost_relay`, health checks, auto-probe, autopilot, Telegram.
* Original MIT license + copyright preserved in `integrations/peyvand-gost/LICENSE` + `THIRD_PARTY_LICENSES`.

### Advanced FRP methods

* `frp-quic`, `frp-wss-cdn`, `frp-kcp-turbo`, `frp-tcpmux-sni`, `frp-xtcp`, `frp-sudp`, `frp-stealth-tls`.
* `frp-wss-cdn`: customizable SNI / WebSocket Host + CDN fronting; `frp-tcpmux-sni`: HTTP CONNECT + TLS SNI multiplexing over 443; `frp-xtcp`, `frp-sudp`; `frp-stealth-tls`: `transport.tls.disableCustomTLSFirstByte = true`, Proxy Protocol v2, compression + encryption, TLS 1.3 + `transport.tls.force`.
* `peyvand frp-render`, `peyvand-manager frp-advanced`, `render_frp_advanced_*`, health checks, auto-setup, auto-probe, autopilot, Telegram.

### Quick start

```bash
# install + health check Peyvand-Gost (requires Go for source build)
bash scripts/peyvand-gost-install.sh install
bash scripts/peyvand-gost-install.sh check

# inspect generated Peyvand-Gost relay config + systemd unit
peyvand peyvand-gost-relay peyvand-gost-relay-tls --listen 0.0.0.0:443

# inspect rendered FRP advanced configs
peyvand frp-render frp-stealth-tls --server-addr 203.0.113.10 --port 443

# novel transports are selectable anywhere peyvand transports are; e.g.
peyvand-manager peyvand-gost-relay peyvand-gost-relay-wss --listen 0.0.0.0:443
# append e.g. sadaf://EXIT_IP:2084 nafas://EXIT_IP:2085 tufan://EXIT_IP:2086+EXIT_IP:2087 peygham://EXIT_IP:2087
```
