# Khaymali Tunnel · تانل خایمالی

نسخهٔ سورس این راهنما: **0.22.13** · مجوز: **MIT**

این فایل برای کسی نوشته شده که **هیچ‌چیز از تانل، لینوکس و فیلترینگ بلد نیست**. هر دستور را خط‌به‌خط توضیح می‌دهد. اگر فقط همین را بخوانید و دستورها را کپی کنید، تانل بالا می‌آید.

English (short): [Jump to English](#english-short)

- مشخصات فنی: [docs/SPEC.md](docs/SPEC.md)
- تنظیمات پیشرفته: [docs/ADVANCED-FA.md](docs/ADVANCED-FA.md)
- امنیت: [SECURITY.md](SECURITY.md)
- تغییرات قدیمی: [CHANGELOG.md](CHANGELOG.md)

---

## ۰. در یک جمله چیست؟

خایمالی یک **تونل رمزنگاری‌شده** است. یک برنامه روی **سرور خارج** (اینترنت آزاد) و یک برنامه روی **سرور ایران** (یا هر جا که فیلتر است) اجرا می‌شود. ترافیک شما از ایران به خارج می‌رود، آنجا رمزگشایی می‌شود و به مقصد واقعی (سایت، تلگرام، …) می‌رسد.

شما **دو سرور لینوکس** لازم دارید. گوشی یا لپ‌تاپ فقط به سرور ایران وصل می‌شود.

```text
گوشی / لپ‌تاپ
      │  SOCKS روی 127.0.0.1:1080  یا  پورت فوروارد
      ▼
سرور ایران   =  Entry     (ورودی)
      │  تونل رمزشده Noise_IK  (TCP / UDP / WSS / …)
      ▼
سرور خارج    =  Exit      (خروجی)
      │
      ▼
اینترنت آزاد (سایت‌ها)
```

نقش سوم اختیاری است: **Bridge**. فقط وقتی ایران مستقیم به خارج نمی‌رسد. مبتدی فعلاً Bridge نگذارد.

---

## ۱. کلماتی که همین‌جا یاد می‌گیرید

| کلمه | معنی ساده |
|------|-----------|
| **Entry** | برنامه روی سرور ایران. کاربر به این وصل می‌شود. |
| **Exit** | برنامه روی سرور خارج. ترافیک را به اینترنت آزاد می‌فرستد. |
| **کلید خصوصی** | رمز شما. مثل پسورد. **هرگز** برای کسی نفرستید. ۶۴ حرف هگز است. |
| **کلید عمومی** | قفلِ جفتِ همان کلید. فرستادنش امن است. باز هم ۶۴ حرف هگز. |
| **`--allow`** | روی Exit می‌گوید: فقط این کلید عمومی Entry حق ورود دارد. |
| **`--exit-pub`** | روی Entry می‌گوید: فقط به این کلید عمومی Exit وصل شو. |
| **حامل / carrier** | شکل ظاهری تونل روی سیم: TCP، UDP، WebSocket، WSS، Ktunnel و … |
| **Camo** | تونل را شبیه ترافیک TLS یک سایت معمولی نشان می‌دهد تا کمتر فیلتر شود. |
| **SOCKS5** | یک نوع پروکسی. مرورگر یا تلگرام به `127.0.0.1:1080` وصل می‌شود. |
| **Autopilot** | اگر تونل کاملاً قطع شد، خودش بین exitها جابه‌جا می‌شود. |
| **هوش / Intelligence** | مدام کیفیت مسیر را اندازه می‌گیرد (تأخیر، قطعی، سرعت). |
| **Preferred** | «مسیر ترجیحی» فقط برای اتصال‌های **جدید**. اتصال زنده را قطع نمی‌کند. |
| **systemd** | سرویسی که بعد از ریبوت سرور، برنامه را دوباره بالا می‌آورد. |
| **هگز** | عدد فقط با `0-9` و `a-f`. کلید خایمالی ۶۴ کاراکتر است. |

---

## ۲. قبل از هر کار این را بدانید

1. سیستم‌عامل هر دو سرور باید **لینوکس** باشد (Ubuntu 22.04 یا 24.04 راحت‌تر است). ویندوز سرور نه.
2. پردازنده **amd64** یا **arm64**.
3. روی هر دو سرور باید **root** باشید (`sudo -i`).
4. ساعت دو سرور نباید بیشتر از حدود ۲ دقیقه اختلاف داشته باشد. اگر اختلاف زیاد باشد اتصال رد می‌شود.
5. پورت Exit (مثلاً `443` یا `4440`) باید از ایران به خارج باز باشد. در فایروال خارج آن را باز کنید.
6. کلید خصوصی را در چت، اسکرین‌شات یا گیت‌هاب نگذارید.

حداقل سخت‌افزار: یک VPS کوچک خارج + یک VPS ایران. هر کدام ۱ هسته و ۵۱۲ مگابایت رم برای تست کافی است.

---

## ۳. نصب برنامه (روی هر دو سرور)

با root این یک خط را بزنید. اسکریپت باینری را در `/usr/local/bin/khaymali` می‌گذارد.

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/khaymali/main/install.sh)
```

اگر اینترنت گیت‌هاب فیلتر است و فایل زیپ سورس را خودتان دارید:

```bash
sudo apt update
sudo apt install -y curl ca-certificates build-essential pkg-config
# Rust 1.85 — اگر cargo ندارید از https://rustup.rs نصب کنید
cd khaymali-main
cargo build --release --locked
sudo install -m 0755 target/release/khaymali /usr/local/bin/khaymali
```

چک کنید نصب شده:

```bash
khaymali
```

باید متن راهنمای دستورها را ببینید، نه `command not found`.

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

روی **هر سرور جدا** یک جفت کلید بسازید. کلید Exit و کلید Entry یکی نیستند.

```bash
khaymali keygen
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
|----|-------------|
| `private` | فقط روی **همان سرور** بماند. این `--key` است. |
| `public` | این را به سرور **مقابل** می‌دهید. |
| `ui-tag` و `check-code` | برای چک چشمی در منو. برای بالا آمدن تونل لازم نیست. |
| `sha256` | اثرانگشت کلید عمومی. اگر شک دارید کلید درست را فرستاده‌اید، این را مقایسه کنید. |

یک راز جدا برای استتار (Camo). **یک بار** بسازید و **همان رشته** را هم روی Exit و هم روی Entry بگذارید:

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

فرض: آی‌پی عمومی خارج `203.0.113.10` است. پورت `4440`.  
کلید خصوصی Exit را `EXIT_PRIVATE` و کلید عمومی Entry را `ENTRY_PUBLIC` گذاشته‌ایم.

### ۵.۱ meaning هر فلگ

```bash
sudo khaymali exit \
  --listen 0.0.0.0:4440 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC"
```

| خط | معنی |
|----|------|
| `sudo` | با دسترسی ریشه، چون پورت و سرویس سیستم می‌خواهد. |
| `khaymali exit` | «من خروجی هستم.» |
| `--listen 0.0.0.0:4440` | روی همه کارت‌شبکه‌ها، پورت ۴۴۴۰ گوش بده. `0.0.0.0` یعنی از اینترنت هم قبول کن، نه فقط localhost. |
| `--key "..."` | کلید **خصوصی خود Exit**. ۶۴ هگز. |
| `--allow "..."` | کلید **عمومی Entry**. اگر این را نگذارید برنامه اصلاً بالا نمی‌آید: `need at least one --allow`. |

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

باید `khaymali` را در حالت LISTEN ببینید.

### ۵.۲ Camo روی Exit (پیشنهاد برای ایران)

Camo ترافیک را شبیه HTTPS نشان می‌دهد. روی Exit باید یک **سایت طعمه** (fallback) هم بدهید. اگر کسی بدون کلید وصل شد، به آن سایت فرستاده می‌شود، نه اینکه ساکت بماند (ساکت ماندن خودش مشکوک است).

```bash
sudo khaymali exit \
  --listen 0.0.0.0:443 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-fallback "example.com:443"
```

| فلگ اضافه | معنی |
|-----------|------|
| پورت `443` | پورت استاندارد HTTPS. فیلتر کمتر به آن گیر می‌دهد، ولی باید روی سرور آزاد باشد. |
| `--camo-secret` | همان خروجی `khaymali secret`. حداقل ۱۶ بایت (۳۲ هگز)؛ خروجی `secret` ۳۲ بایت است و درست است. |
| `--camo-fallback` | میزبان:پورت یک سایت واقعی. کلاینت‌های ناشناس به آنجا می‌روند. |

اگر Camo بگذارید ولی fallback نگذارید، برنامه هشدار می‌دهد: پروب‌های ناشناس جواب نمی‌گیرند.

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
|----|------|
| `khaymali entry` | «من ورودی هستم.» |
| `--key` | کلید **خصوصی Entry** (نه کلید Exit). |
| `--exit-pub` | کلید **عمومی Exit**. اگر عوضی باشد، هندشیک رمز fail می‌شود. |
| `--exit "IP:PORT"` | آدرس سرور خارج. این همان `--listen` خروج است. |
| `--socks 127.0.0.1:1080` | پروکسی محلی. برنامه‌ها این را به‌عنوان SOCKS5 می‌گذارند. |

همان secret محیط:

```bash
export KHAYMALI_KEY="ENTRY_PRIVATE"
```

اگر Camo روی Exit روشن است، Entry هم باید همان secret و یک اسم سایت (SNI) داشته باشد:

```bash
sudo khaymali entry \
  --key "ENTRY_PRIVATE" \
  --exit-pub "EXIT_PUBLIC" \
  --exit "203.0.113.10:443" \
  --socks "127.0.0.1:1080" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-sni "example.com"
```

| فلگ | معنی |
|-----|------|
| `--camo-sni` | اسمی که در سلام TLS دیده می‌شود. بهتر است با دامنهٔ fallback یا یک دامنهٔ واقعی هم‌خوان باشد. |

### تست خیلی کوچک

روی سرور ایران:

```bash
curl -sS --max-time 20 -x socks5h://127.0.0.1:1080 https://ifconfig.me
```

اگر آی‌پی چاپ‌شده همان **آی‌پی سرور خارج** باشد، تونل کار می‌کند.  
`socks5h` یعنی اسم دامنه هم از تونل رد شود (درست است). `socks5` بدون `h` گاهی DNS را لو می‌دهد.

---

## ۷. چند مسیر همزمان — حالت قوی (پیشنهاد واقعی)

اگر فقط یک `--exit` داشته باشید، برنامه چیزی برای عوض کردن ندارد.  
با **دو یا بیشتر** `--exit`، از نسخه 0.22.13 **Autopilot خودش روشن** است (مگر `--no-autopilot` بزنید). هوش مسیر هم پیش‌فرض روشن است (مگر `KHAYMALI_PATH_INTEL=off`).

روی **Exit** باید همان پورت‌ها را هم گوش بدهد. مثال:

```bash
sudo khaymali exit \
  --listen 0.0.0.0:443 \
  --udp-listen 0.0.0.0:4440 \
  --ktunnel-listen 0.0.0.0:4441 \
  --ws-listen 0.0.0.0:8443 \
  --wss-listen 0.0.0.0:8444 \
  --key "EXIT_PRIVATE" \
  --allow "ENTRY_PUBLIC" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-fallback "example.com:443"
```

| فلگ listen | حامل |
|------------|------|
| `--listen` | TCP (و اگر camo باشد، TCP استتارشده) |
| `--udp-listen` | UDP |
| `--ktunnel-listen` | Ktunnel |
| `--ws-listen` | WebSocket |
| `--wss-listen` | WebSocket روی TLS |

روی **Entry**:

```bash
sudo khaymali entry \
  --key "ENTRY_PRIVATE" \
  --exit-pub "EXIT_PUBLIC" \
  --socks "127.0.0.1:1080" \
  --pool 16 \
  --exit "203.0.113.10:443" \
  --exit "udp://203.0.113.10:4440" \
  --exit "ktunnel://203.0.113.10:4441" \
  --exit "wss://203.0.113.10:8444" \
  --camo-secret "CAMO_SECRET_HEX" \
  --camo-sni "example.com" \
  --alert-telegram "123456:ABCDEF:CHAT_ID"
```

| خط | معنی |
|----|------|
| `--pool 16` | تا ۱۶ اتصال آماده به خارج نگه دار تا کلیک کاربر معطل هندشیک نشود. |
| `--exit` بدون پیشوند | TCP (با camo اگر secret داده باشید). |
| `udp://` | همان UDP. |
| `ktunnel://` | حامل Ktunnel. |
| `wss://` | وب‌سوکت رمزشده. |
| هر `--exit` جدا | یک مسیر. برنامه بین آن‌ها کیفیت را مقایسه می‌کند. |
| `--alert-telegram` | ربات تلگرام. شکل دقیق: `توکن_ربات:شناسه_چت`. توکن خودش یک `:` دارد، پس جداکنندهٔ آخر، چت‌آیدی است. مثال واقعی: `123456789:AAHxxxx:-100123`. |

تلگرام:

1. در تلگرام به `@BotFather` بگویید `/newbot` و توکن را بردارید.
2. به ربات خودتان یک پیام بدهید.
3. شناسه چت عددی را بردارید (برای گروه معمولاً منفی است، مثل `-100...`).
4. فلگ را بگذارید. هر حدود **۲ ساعت** یک گزارش می‌آید: چند لینک زنده است، شدت شبکه، مسیر ترجیحی، و کارهایی که نگهبان کرده. اگر مسیر خارج ناگهان بمیرد، همان لحظه هم پیام می‌آید.

### این‌ها خودکارند؛ لازم نیست فلگ جدا بزنید

| رفتار | کی |
|--------|-----|
| هوش مسیر | همیشه، مگر `KHAYMALI_PATH_INTEL=off` |
| تطبیق سرعت/قطعی (adapt) | همیشه، مگر `--no-adapt` |
| Autopilot | اگر حداقل ۲ تا `--exit` باشد، مگر `--no-autopilot` |
| جابه‌جایی نرم | هر ~۹۰ ثانیه امتیاز می‌دهد و فقط اتصال **جدید** را به مسیر بهتر می‌برد |
| گزارش تلگرام | هر ~۲ ساعت، اگر `--alert-telegram` باشد |
| نگهبان «ایران باز است ولی خارج مرده» | اگر کاربر وصل است ولی بایت به خارج نمی‌رود (~۹۰ ثانیه)، مسیر اجباری را رها می‌کند تا گیر نکند |

Autopilot **سخت** فقط وقتی تونل واقعاً down است سوییچ می‌کند، بعد حدود ۴۵ ثانیه چک می‌کند و اگر بد بود برمی‌گردد. اتصال سالم را بی‌دلیل نمی‌کشد.

فلگ‌های اختیاری اتوپایلت:

| فلگ | پیش‌فرض جدید | معنی |
|-----|----------------|------|
| `--ap-down 3` | ۳ دقیقه | چند دقیقه down باشد بعد سوییچ سخت |
| `--ap-cooldown 20` | ۲۰ دقیقه | فاصله بین دو سوییچ سخت |
| `--ap-per-day 12` | ۱۲ | سقف سوییچ در روز |
| `--ap-quiet 2-6` | خاموش | در این ساعت‌ها سوییچ نکن |
| `--no-autopilot` | — | اصلاً سوییچ سخت نکن |

---

## ۸. بعد از بالا آمدن چه ببینید

روی Entry، همان لحظهٔ شروع یک **خلاصهٔ زنده** در لاگ چاپ می‌شود. بعداً هم:

```bash
khaymali brief
khaymali status
khaymali health
khaymali autopilot
```

`brief` متن فارسی/انگلیسی است: مسیرها، امتیاز هوش، اتوپایلت.  
سوکت پیش‌فرض Entry این است: `/run/khaymali/entry.sock`  
اگر جای دیگر است:

```bash
khaymali brief --control /run/khaymali/entry.sock
```

خواندن لاگ سرویس:

```bash
journalctl -u khaymali-entry -f
```

`-f` یعنی زنده دنبال کن. با Ctrl+C بیرون بیایید.

---

## ۹. که بعد از ریبوت نمیرَد (systemd)

فایل نمونه در ریپو: [deploy/systemd/khaymali-exit.service](deploy/systemd/khaymali-exit.service) و [deploy/systemd/khaymali-entry.service](deploy/systemd/khaymali-entry.service).

### Exit — `/etc/khaymali/exit.env`

```bash
sudo tee /etc/khaymali/exit.env >/dev/null <<'EOF'
KHAYMALI_KEY=EXIT_PRIVATE_64_HEX
EOF
sudo chmod 600 /etc/khaymali/exit.env
```

سرویس را با همان فلگ‌هایی که در بخش ۵ تست کردید بنویسید. نمونه:

```bash
sudo tee /etc/systemd/system/khaymali-exit.service >/dev/null <<'EOF'
[Unit]
Description=Khaymali Exit
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
EnvironmentFile=/etc/khaymali/exit.env
ExecStart=/usr/local/bin/khaymali exit --listen 0.0.0.0:4440 --allow ENTRY_PUBLIC_64_HEX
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

`EnvironmentFile` متغیر `KHAYMALI_KEY` را می‌دهد. در `ExecStart` دوباره `--key` لازم نیست.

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
  --exit 203.0.113.10:443 \
  --exit udp://203.0.113.10:4440 \
  --camo-sni example.com \
  --alert-telegram 123456:TOKENPART:CHATID \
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

یا بعد از نصب واحدها:

```bash
sudo khaymali up
sudo khaymali down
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
|-----|------|
| `-N` | فقط تونل، شل باز نکن. |
| `-L 1080:127.0.0.1:1080` | پورت ۱۰۸۰ لپ‌تاپ را ببر به پورت ۱۰۸۰ خود سرور ایران. |
| این پنجره را نبندید | تا وقتی باز است پروکسی زنده است. |

بعد در فایرفاکس: Settings → Network → SOCKS Host `127.0.0.1` پورت `1080`، نوع SOCKS5، و «Proxy DNS» روشن.

تلگرام دسکتاپ: Settings → Advanced → Connection type → SOCKS5 → `127.0.0.1` و `1080`.

### ب) فوروارد پورت

اگر بخواهید یک سرویس مشخص (مثلاً پنل) از بیرون در دسترس باشد، روی Entry:

```bash
--forward "2087@name=panel,target=127.0.0.1:443"
```

کاربر به **آی‌پی ایران** و پورت `2087` وصل می‌شود و ترافیک از تونل به `127.0.0.1:443` روی Exit می‌رود. این را فقط برای چیزی که واقعاً لازم است باز کنید.

---

## ۱۱. برنامه چطور «بهترین» را انتخاب می‌کند؟

لازم نیست این بخش را برای بالا آوردن حفظ کنید. برای فهمیدن است.

1. هر اتصال واقعی (موفق یا ناموفق) یک نمونه به **هوش** می‌دهد: تأخیر، قطعی، سرعت.
2. **Health** برای هر آدرس Exit یک امتیاز می‌سازد. امتیاز هوش تا حدود ۳۵٪ در انتخاب اثر دارد.
3. هر ~۹۰ ثانیه **بهینه‌ساز نرم** بهترین آدرس را `preferred` می‌کند. فقط dial بعدی. استریم باز قطع نمی‌شود.
4. اگر داده حرکت نکند ولی کاربر هنوز وصل باشد، **نگهبان** فکر می‌کند مسیر خارج مرده (مشکل بعضی تانل‌ها که ایران را باز نشان می‌دهند ولی خارج قطع است). اجبار مسیر را پاک می‌کند و مسیر دیگر را ترجیح می‌دهد.
5. اگر همه‌چیز down شود، **Autopilot** بین `--exit`ها تست واقعی می‌زند و یکی را مجبور می‌کند، بعد تأیید می‌کند.
6. هستهٔ حامل‌ها (`tcp+camo`, `wss`, `kcp-fec`, `udp`, `ktunnel`, `spoof-wg`, …) برای شرایط سخت امتیاز جدا دارد: لاس بالا به نفع FEC، فیلتر شدید به نفع Camo/WSS.

دیدن حامل‌های شناخته‌شده:

```bash
khaymali transports
```

---

## ۱۲. وقتی خراب شد — به همین ترتیب بروید

| علامت | کار |
|--------|-----|
| `command not found` | نصب نشده یا PATH نیست. بخش ۳. |
| `need at least one --allow` | روی Exit کلید عمومی Entry را نداده‌اید. |
| `missing --key` | نه فلگ `--key` هست نه `KHAYMALI_KEY`. |
| وصل نمی‌شود، ساعت | `timedatectl` روی هر دو سرور. اختلاف زیاد = رد شدن. |
| پورت بسته | از ایران: `nc -vz IP_EXIT 443`. اگر timeout است فایروال خارج یا فیلتر پورت است. پورت یا حامل را عوض کنید. |
| curl آی‌پی ایران را نشان می‌دهد | پروکسی را نگرفته. `socks5h` و پورت ۱۰۸۰ را چک کنید. |
| curl آی‌پی خارج را نشان می‌دهد | تونل سالم است. اگر سایت باز نمی‌شود مشکل مرورگر/DNS است نه خود تونل. |
| یک مسیر مرده و بقیه زنده‌اند | صبر کنید یا `khaymali brief`. با چند `--exit` باید preferred عوض شود. |
| بعد از ریبوت مرده | `systemctl enable` نزده‌اید. بخش ۹. |
| تلگرام ساکت است | به ربات پیام داده‌اید؟ چت‌آیدی درست است؟ `--alert-telegram` در سرویس هست؟ |
| خواستید برگردید به رفتار ثابت | `--no-adapt --no-autopilot` و `KHAYMALI_PATH_INTEL=off`. |

لاگ:

```bash
journalctl -u khaymali-entry -n 100 --no-pager
journalctl -u khaymali-exit -n 100 --no-pager
```

تشخیص متنی آفلاین (علائم را انگلیسی یا متن لاگ بدهید):

```bash
khaymali diagnose "handshake timeout loss"
```

---

## ۱۳. کارهایی که نکنید

- کلید خصوصی را در گیت، تلگرام عمومی، یا اسکرین‌شات نگذارید.
- SOCKS را روی `0.0.0.0` باز نکنید مگر دقیقاً بدانید فایروال جلوِ آن است. پیش‌فرض `127.0.0.1` درست است.
- `--allow-private` را بی‌دلیل نزنید. این اجازه می‌دهد تونل به آدرس‌های داخلی شبکهٔ Exit برسد.
- حالت `KHAYMALI_NLP_MODE=active` را همان روز اول نگذارید. پیش‌فرض shadow فقط پیشنهاد می‌دهد و تونل را عوض نمی‌کند. active را بعد از اینکه مسیر پایدار دیدید.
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

Bridge متن ترافیک را نمی‌بیند. فقط فوروارد می‌کند. روی Entry باید `--bridge-listen` و `--allow-bridge` کلید عمومی Bridge باشد. اگر مسیر مستقیم کار می‌کند این بخش را نادیده بگیرید.

---

## ۱۵. ساخت از سورس و تست

```bash
cargo build --release --locked
bash scripts/verify_build_and_tests.sh
```

Rust مورد انتظار در [rust-toolchain.toml](rust-toolchain.toml) است (۱.۸۵).

---

## English (short)

Khaymali is an open-source (MIT) Rust tunnel: **Entry** (censored side) ↔ optional **Bridge** ↔ **Exit** (free internet), with Noise_IK.

1. Install: `bash <(curl -fsSL https://raw.githubusercontent.com/DevSorena/khaymali/main/install.sh)`
2. On each host: `khaymali keygen` → keep `private`, copy `public` to the other host.
3. Exit: `khaymali exit --listen 0.0.0.0:4440 --key EXIT_PRIVATE --allow ENTRY_PUBLIC`
4. Entry: `khaymali entry --key ENTRY_PRIVATE --exit-pub EXIT_PUBLIC --exit EXIT_IP:4440 --socks 127.0.0.1:1080`
5. Test: `curl -sS -x socks5h://127.0.0.1:1080 https://ifconfig.me` should print the Exit IP.

Two or more `--exit` values turn on autopilot. Path intelligence is on by default. `--alert-telegram BOT_TOKEN:CHAT_ID` sends a status digest about every 2 hours. Read the Persian sections above for a line-by-line walkthrough.

Docs: [docs/SPEC.md](docs/SPEC.md) · Security: [SECURITY.md](SECURITY.md)
