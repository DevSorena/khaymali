# تنظیمات پیشرفته خایمالی

این صفحه برای وقتی است که تونل ساده بالا آمده و می‌خواهید چند مسیر، استتار، پول، اتوپایلت، FEC، فوروارد و مانیتور را خودتان تنظیم کنید. اگر هنوز نصب نکرده‌اید اول [README.md](../README.md) را بخوانید.

نسخه: **0.22.13**

هر بخش یک دستور کامل دارد. مقدارهای `203.0.113.10` و کلیدها را با مقدار خودتان عوض کنید.

---

## ۱. شکل آدرس `--exit`

هر بار `--exit` یک مسیر جدا است. پیشوند، حامل را مشخص می‌کند.

| آدرس | حامل | Exit باید چه چیزی گوش بدهد |
|------|------|------------------------------|
| `203.0.113.10:443` | TCP (اگر camo باشد، TCP استتارشده) | `--listen 0.0.0.0:443` |
| `udp://203.0.113.10:4440` | UDP + ARQ/FEC | `--udp-listen 0.0.0.0:4440` |
| `ktunnel://203.0.113.10:4441` | Ktunnel | `--ktunnel-listen 0.0.0.0:4441` |
| `ws://203.0.113.10:8443` | WebSocket | `--ws-listen 0.0.0.0:8443` |
| `wss://203.0.113.10:8444` | WSS | `--wss-listen 0.0.0.0:8444` |
| `ssh://user@203.0.113.10:22` | حامل SSH | کلید SSH روی میزبان |
| `spoof://...` | Spoof | تنظیم جدا با `khaymali spoof` |
| `auto://203.0.113.10:443` | انتخاب خودکار بین شکل‌های پشتیبانی‌شدهٔ همان مقصد | listenهای مربوط روی Exit |

ته آدرس می‌تواند سیاست پول باشد (بدون فاصله):

```text
203.0.113.10:443;w=3;p=0;max=32
198.51.100.9:443;w=1;p=1;standby
203.0.113.10:4440;drain
```

| تکه | معنی |
|-----|------|
| `w=3` | وزن. در حالت `balance` مسیر سنگین‌تر بیشتر ترافیک می‌گیرد. |
| `p=0` | اولویت. عدد کوچک‌تر زودتر انتخاب می‌شود. در `failover` مهم است. |
| `max=32` | سقف اتصال زنده روی این آدرس. بیشتر از آن به بقیه می‌رود. |
| `standby` | فقط وقتی اصلی‌ها خراب‌اند وارد می‌شود. |
| `drain` | اتصال جدید به این آدرس نرود. اتصال فعلی می‌ماند تا تمام شود. |

همان کار را زنده، بدون ری‌استارت، از سوکت کنترل هم می‌توانید بکنید:

```bash
khaymali pool status
khaymali pool drain 198.51.100.9:443
khaymali pool undrain 198.51.100.9:443
khaymali pool failback
```

---

## ۲. حالت پول

```bash
--pool-mode latency
--failback auto
```

| `--pool-mode` | کی انتخاب می‌شود |
|---------------|------------------|
| `failover` | کمترین `p`. اگر افتاد بعدی. پیش‌فرض مناسب «یک اصلی + یک یدک». |
| `balance` | تصادفی بر اساس `w`. برای پخش بار بین دو Exit سالم. |
| `sticky` | یک کاربر/جریان روی همان Exit می‌ماند تا لازم شود عوض شود. |
| `latency` | کمترین RTT اندازه‌گیری‌شده. برای سرعت. |
| `least` | کمترین اتصال زنده نسبت به وزن. وقتی یکی شلوغ است. |

| `--failback` | معنی |
|--------------|------|
| `auto` | وقتی Exit اصلی برگشت، ترافیک جدید برگردد سمت آن. |
| `manual` | همان‌جا بماند تا خودتان `khaymali pool failback` بزنید. |

`--pool 16` تعداد اتصال آماده (dial از قبل) است، نه تعداد کاربر.  
`--pool-max` سقف رشد وقتی adapt روشن است.  
`--max-age SECS` بعد از این مدت یک لینک آماده دور ریخته و تازه ساخته می‌شود تا لینک نیمه‌مرده نماند.

پیشنهاد سرعت روی یک Exit و چند حامل:

```bash
--pool-mode latency --failback auto --pool 16 --pool-max 32 --max-age 600
```

پیشنهاد پایداری (یک اصلی، یکی فقط یدک):

```bash
--exit "203.0.113.10:443;p=0" \
--exit "198.51.100.9:443;p=1;standby" \
--pool-mode failover --failback manual
```

---

## ۳. Camo (استتار TLS)

Secret را یک بار بسازید و **عین همان** را دو طرف بگذارید:

```bash
khaymali secret
```

Exit:

```bash
khaymali exit \
  --listen 0.0.0.0:443 \
  --key "$KHAYMALI_KEY" \
  --allow "ENTRY_PUBLIC" \
  --camo-secret "$KHAYMALI_CAMO_SECRET" \
  --camo-fallback "www.example.com:443" \
  --camo-pad 48
```

Entry:

```bash
--camo-secret "$KHAYMALI_CAMO_SECRET" \
--camo-sni "www.example.com" \
--camo-pad 48
```

| فلگ | حد | معنی |
|-----|-----|------|
| `--camo-secret` | حداقل ۱۶ بایت هگز (۳۲ رقم). خروجی `secret` ۳۲ بایت است. | کلید مشترک استتار. بدون این، `udp://` و `ktunnel://` و `wss://` بالا نمی‌آیند. |
| `--camo-fallback` | فقط Exit | کلاینت بی‌کلید به این سایت واقعی می‌رود، نه سکوت. |
| `--camo-sni` | فقط Entry/Bridge | اسمی که در ClientHello دیده می‌شود. با دامنهٔ fallback یکی باشد بهتر است. |
| `--camo-pad` | حداکثر ۱۰۰۰ | بایت تصادفی اضافه تا طول بسته‌ها یکی نباشد. پیش‌فرض ۴۸. بیشتر از ۲۰۰ معمولاً فایدهٔ کمی دارد و سرعت را کم می‌کند. |

متغیر محیطی به‌جای فلگ: `KHAYMALI_CAMO_SECRET`.

---

## ۴. چند شنونده روی Exit

یک پروسهٔ Exit می‌تواند همزمان چند شکل ترافیک بگیرد:

```bash
khaymali exit \
  --listen 0.0.0.0:443 \
  --udp-listen 0.0.0.0:4440 \
  --ktunnel-listen 0.0.0.0:4441 \
  --ws-listen 0.0.0.0:8443 \
  --wss-listen 0.0.0.0:8444 \
  --key "$KHAYMALI_KEY" \
  --allow "ENTRY_PUBLIC" \
  --allow "ENTRY2_PUBLIC" \
  --camo-secret "$KHAYMALI_CAMO_SECRET" \
  --camo-fallback "www.example.com:443" \
  --metrics 127.0.0.1:9110 \
  --control /run/khaymali/exit.sock
```

| فلگ | نکته |
|-----|------|
| چند `--allow` | هر Entry یک کلید عمومی خودش را دارد. دومی را با `--allow` دوم اضافه کنید. |
| `--allow-private` | اجازهٔ رسیدن تونل به IPهای خصوصی شبکهٔ Exit. پیش‌فرض خاموش است. فقط اگر واقعاً به LAN پشت Exit نیاز دارید. |
| `--metrics 127.0.0.1:9110` | اندپوینت متریک فقط روی localhost. جلوی اینترنت بازش نکنید. |
| `--control` | سوکت دستور زنده. پیش‌فرض Exit: `/run/khaymali/exit.sock`. |
| `--reverse-entry HOST:PORT` | Exit خودش به Entry وصل می‌شود (وقتی ایران ورودی را نمی‌پذیرد ولی خروجی می‌تواند برود بیرون). `--reverse-pool N` تعداد این اتصال‌های برعکس. |
| `--tun khaymali0 --tun-cidr 10.200.0.1/30` | به‌جای فقط SOCKS، یک اینترفیس TUN هم می‌سازد. مسیر لایه ۳. |

فایروال فقط پورت‌هایی را باز کنید که واقعاً listen شده‌اند.

---

## ۵. Entry کامل (پروفایل سخت)

```bash
khaymali entry \
  --key "$KHAYMALI_KEY" \
  --exit-pub "EXIT_PUBLIC" \
  --socks 127.0.0.1:1080 \
  --pool 16 \
  --pool-max 32 \
  --max-age 600 \
  --mux-carriers 4 \
  --pool-mode latency \
  --failback auto \
  --exit "203.0.113.10:443;p=0" \
  --exit "udp://203.0.113.10:4440;p=1" \
  --exit "ktunnel://203.0.113.10:4441;p=2" \
  --exit "wss://203.0.113.10:8444;p=1" \
  --camo-secret "$KHAYMALI_CAMO_SECRET" \
  --camo-sni "www.example.com" \
  --camo-pad 48 \
  --autopilot \
  --ap-down 3 \
  --ap-cooldown 20 \
  --ap-per-day 12 \
  --ap-quiet 2-6 \
  --ap-carriers tcp,udp,ktunnel,wss \
  --alert-telegram "123456789:AAHxxxx:-100123456" \
  --metrics 127.0.0.1:9109 \
  --control /run/khaymali/entry.sock
```

| فلگ | اگر حذف شود |
|-----|-------------|
| `--mux-carriers 4` | چند جریان روی یک لینک. `--no-mux` خاموشش می‌کند (پایدارتر، کمی کندتر در تعداد زیاد اتصال). |
| بدون `--no-session-resume` | قطع کوتاه لینک، نشست را از سر نمی‌سازد. اگر باگ دیدید موقتاً `--no-session-resume`. |
| `--no-adapt` | اندازهٔ chunk و pacing ثابت می‌ماند. هوش همچنان می‌تواند امتیاز بدهد ولی دستکاری عملکرد کمتر می‌شود. |
| `--autopilot` | با ۲ تا `--exit` از 0.22.13 خودش روشن است. این فلگ یعنی حتی اگر یک exit دارید هم صریحاً روشن باشد (با یک exit فقط هشدار می‌دهد که چیزی برای سوییچ نیست). |
| `--no-autopilot` | سوییچ سخت خاموش. جابه‌جایی نرم `preferred` همچنان هست. |
| `--ap-down 3` | دقیقهٔ down قبل از سوییچ سخت. کمتر از ۱ نگذارید؛ نوسان کوتاه باعث پرش می‌شود. |
| `--ap-cooldown 20` | حداقل فاصلهٔ دو سوییچ سخت، دقیقه. |
| `--ap-per-day 12` | سقف روز. بعد از آن تا فردا صبر می‌کند. |
| `--ap-quiet 2-6` | ساعت سرور (با `KHAYMALI_TZ_OFFSET_MIN`). ایران: `210` یعنی UTC+3:30. در این ساعت سوییچ سخت نمی‌کند. |
| `--ap-carriers tcp,udp,ktunnel,wss` | فقط این حامل‌ها در لیست سوییچ. خالی = همه. |
| `--ap-no-path-test` | قبل از سوییچ، تست واقعی مسیر نزند. توصیه نمی‌شود. |
| `--ap-state /var/lib/khaymali/autopilot.state` | تاریخچه. `off` یعنی روی دیسک ننویسد. |
| `--adapt-state /var/lib/khaymali/entry-adapt.state` | حافظهٔ الگوی قطعی. `off` یعنی بعد از ریستارت فراموش کند. |

منطقهٔ زمانی برای quiet:

```bash
# در entry.env
KHAYMALI_TZ_OFFSET_MIN=210
```

---

## ۶. FEC و UDP

گیرنده تنظیم نمی‌خواهد. فرستنده:

```bash
# در EnvironmentFile سرویس
KHAYMALI_FEC=auto
```

| مقدار | رفتار | سربار تقریبی |
|-------|--------|----------------|
| `off` | بدون parity | ۰٫ برای خط تمیز و حداکثر سرعت. |
| `light` | ۱ parity هر ۸ بسته | ~۱۲٪ |
| `moderate` | پیش‌فرض، سازگار با نسخه‌های قبلی | ~۲۵٪ |
| `aggressive` | ۱ parity هر ۲ بسته | ~۵۰٪. خط خیلی بد. |
| `auto` | بر اساس بازفرست، بین سطح‌ها جابه‌جا می‌شود | متغیر |

اگر فقط TCP/WSS دارید این متغیر اثری روی همان حامل ندارد. برای `udp://` مهم است.

---

## ۷. هوش، NLP و گزارش

| متغیر | مقدار امن | معنی |
|--------|-----------|------|
| `KHAYMALI_PATH_INTEL` | خالی = روشن | `off` یا `shadow` یا `0` خاموشش می‌کند. روشن یعنی امتیاز مسیر در انتخاب Exit اثر دارد (حدود ±۳۵٪). |
| `KHAYMALI_NLP_MODE` | `shadow` | `shadow` فقط تشخیص می‌دهد. `active` واقعاً chunk/pacing/حامل پیشنهادی را اعمال می‌کند و اگر بد شد برمی‌گردد. `off` خاموش. |
| `KHAYMALI_NLP_ONLINE_LEARNING` | `0` | `1` وزن مدل را با ترافیک شما عوض می‌کند. فقط وقتی لاگ و مدل را زیر نظر دارید. |
| `KHAYMALI_NLP_MODEL_PATH` | خالی | فایل مدل. بدون آن از وزن ثابت داخل برنامه استفاده می‌شود. |
| `KHAYMALI_NLP_CANDIDATE_PATH` | خالی | مدل آزمایشی. با `promote-nlp-candidate` جایگزین مدل اصلی می‌شود. |
| `KHAYMALI_RISK_CALIBRATOR_PATH` | خالی | کالیبرهٔ احتمال افت. اختیاری. |

دستور:

```bash
khaymali harsh-nlp status
khaymali harsh-nlp mode shadow
khaymali harsh-nlp mode active
```

`active` حداکثر چند تغییر در دقیقه می‌زند. اگر سرعت بدتر شود برمی‌گردد و مدتی قفل می‌شود (حدود ۱۲۰ ثانیه در این نسخه). روز اول روی `shadow` بمانید.

گزارش زنده:

```bash
khaymali brief
khaymali status
khaymali health
khaymali autopilot
```

تلگرام دو کانال جدا دارد:

| کانال | کار |
|-------|-----|
| `--alert-telegram BOTTOKEN:CHAT_ID` | هشدار قطع/وصل و گزارش حدوداً هر ۲ ساعت از بهینه‌ساز. توکن خودش `:` دارد؛ جداکنندهٔ چت، آخرین `:` است. |
| `khaymali tgbot --token TOKEN --admin CHAT_ID` | ربات دستوری: `/status` `/pool` `/health` `/autopilot`. فقط همان chat idها جواب می‌گیرند. |

اگر تلگرام از خود سرور ایران باز نمی‌شود:

```bash
--alert-proxy socks5h://127.0.0.1:1080
```

یا هشدار را از سرور خارج بفرستید، نه از ایران.

وب‌هوک عمومی:

```bash
--alert-webhook https://example.com/hook
# یا
KHAYMALI_ALERT_WEBHOOK=https://example.com/hook
KHAYMALI_ALERT_TELEGRAM=123:TOKEN:-100123
```

---

## ۸. فوروارد پورت (لایه ۴)

کاربر به **آی‌پی ایران** وصل می‌شود؛ Entry از داخل تونل به یک آدرس روی Exit (یا پشت آن) می‌رسد.

```bash
--forward "443@name=web,target=127.0.0.1:443,quota=1T,rate=100M,proxy=v2"
--forward "2053=443@name=alt,quota=50G"
--forward "2083"
```

| تکه | معنی |
|-----|------|
| `443` | پورت شنود روی Entry |
| `2053=443` | روی ایران ۲۰۵۳ را بگیر، آن‌ور به ۴۴۳ بفرست |
| `name=` | اسم در لاگ و status |
| `target=127.0.0.1:443` | مقصد نهایی سمت Exit. پیش‌فرض همان پورت روی localhost خروج است |
| `quota=1T` | بعد از این حجم فوروارد قطع می‌شود. پسوند K/M/G/T |
| `rate=100M` | سقف سرعت |
| `proxy=v2` | PROXY protocol نسخه ۲ برای اینکه برنامهٔ پشت Exit، آی‌پی واقعی کاربر را ببیند |
| `failover=helsinki` | برچسب یدک در سوئیت چندخروجی |

زنده:

```bash
khaymali forward ls
khaymali forward add ...
khaymali forward rm ...
```

SOCKS را با `0.0.0.0` عوض نکنید. فوروارد را فقط برای پورت مشخص باز کنید.

---

## ۹. Bridge، مسیر برعکس، TUN

**Bridge** وقتی ایران مستقیم به خارج نمی‌رسد و یک سرور سوم در مسیر است:

```bash
# روی Bridge
khaymali bridge \
  --key "$BRIDGE_KEY" \
  --entry "IRAN_IP:4444" \
  --entry-pub "ENTRY_PUBLIC" \
  --exit "203.0.113.10:443" \
  --pool 8 \
  --camo-secret "$KHAYMALI_CAMO_SECRET" \
  --camo-sni "www.example.com"

# روی Entry
--bridge-listen 0.0.0.0:4444 \
--allow-bridge "BRIDGE_PUBLIC" \
--require-channel-binding
```

`--require-channel-binding` جلوی آن را می‌گیرد که یک Bridge دیگر با کلید دزدیده‌شدهٔ ساده وسط مسیر بنشیند. هر دو طرف باید حمایتش کنند.

**Reverse:** اگر از خارج می‌شود به ایران وصل شد ولی از ایران به خارج نه، روی Exit:

```bash
--reverse-entry IRAN_PUBLIC_IP:4444 --reverse-pool 4
```

**TUN** (کل دستگاه از تونل برود، نه فقط SOCKS):

```bash
khaymali tun \
  --key "$KHAYMALI_KEY" \
  --exit-pub "EXIT_PUBLIC" \
  --exit "203.0.113.10:443" \
  --tun khaymali0 \
  --cidr 10.200.0.2/30 \
  --peer-ip 10.200.0.1 \
  --mtu 1380 \
  --mode tun \
  --route 0.0.0.0/0
```

`--mtu 1380` را اگر سایت‌ها نصفه لود می‌شوند به `1280` یا `1200` کم کنید. `--allow-private` را نزنید مگر مقصد داخل LAN باشد. `--route 0.0.0.0/0` اینترنت خود سرور را هم داخل تونل می‌برد؛ SSH خودتان را قفل نکنید (مسیر SSH به آی‌پی خودتان را جدا نگه دارید).

انتخاب مسیر شماره‌گیری وقتی هم GRE دارید هم آی‌پی عمومی:

```bash
--dial-mode auto \
--dial-gre-addr 10.200.0.1:443 \
--dial-public-addr 203.0.113.10:443
```

زنده: `khaymali dial status` و `khaymali dial set auto|gre|public`.

---

## ۱۰. هسته و مانیتور

```bash
khaymali ops doctor
khaymali ops tune --apply
```

`tune` مقدارهایی مثل BBR، `fq`، بافر سوکت و `tcp_mtu_probing` را پیشنهاد یا اعمال می‌کند. قبلش از سرور بکاپ بگیرید. برگرداندن از نصب‌کننده: `install.sh --revert-tune`.

متریک را فقط localhost بگذارید و با Grafana روی همان ماشین بخوانید. داشبورد نمونه: [deploy/grafana/khaymali-dashboard.json](../deploy/grafana/khaymali-dashboard.json).

```bash
curl -sS http://127.0.0.1:9109/metrics | head
```

---

## ۱۱. سه پروفایل آماده

### حداکثر سرعت (خط نسبتاً تمیز)

```bash
KHAYMALI_FEC=light
KHAYMALI_NLP_MODE=shadow
KHAYMALI_PATH_INTEL=active
```

```text
--pool-mode latency --pool 32 --pool-max 64 --max-age 900
--mux-carriers 8
--exit HOST:443
--exit udp://HOST:4440
```

### فیلتر شدید / قطع زیاد

```bash
KHAYMALI_FEC=auto
KHAYMALI_NLP_MODE=shadow
```

```text
--pool-mode failover --failback auto
--ap-down 2 --ap-cooldown 15 --ap-per-day 18
--exit HOST:443 --exit wss://HOST:8444 --exit ktunnel://HOST:4441 --exit udp://HOST:4440
--camo-sni یک‌دامنهـواقعی --camo-pad 64
```

Exit باید هر چهار listen را داشته باشد. Camo secret دو طرف یکی باشد.

### تغییر حداقل (عیب‌یابی)

```text
--no-autopilot --no-adapt --no-mux --no-session-resume
--pool-mode failover
--exit HOST:443
```

```bash
KHAYMALI_PATH_INTEL=off
KHAYMALI_NLP_MODE=off
KHAYMALI_FEC=off
```

اگر در این حالت کار کرد و در حالت کامل نه، مقصر لایهٔ اضافه است نه خود Noise. یکی‌یکی برگردانید: اول mux، بعد session-resume، بعد autopilot، بعد FEC.

---

## ۱۲. فایل محیط نمونه

`/etc/khaymali/entry.env` با `chmod 600`:

```bash
KHAYMALI_KEY=کلید_خصوصی_۶۴_هگز
KHAYMALI_CAMO_SECRET=خروجی_khaymali_secret
KHAYMALI_TZ_OFFSET_MIN=210
KHAYMALI_FEC=auto
KHAYMALI_NLP_MODE=shadow
KHAYMALI_NLP_ONLINE_LEARNING=0
KHAYMALI_PATH_INTEL=active
KHAYMALI_ALERT_TELEGRAM=123456:AAHxxxx:-100123
```

`/etc/khaymali/exit.env`:

```bash
KHAYMALI_KEY=کلید_خصوصی_Exit
KHAYMALI_CAMO_SECRET=همان_secret
```

بعد از هر تغییر:

```bash
sudo systemctl restart khaymali-entry
sudo systemctl restart khaymali-exit
journalctl -u khaymali-entry -n 40 --no-pager
```

---

## ۱۳. ترتیب عیب‌یابی پیشرفته

1. `khaymali brief` — preferred با forced یکی است؟ forced اگر روی آدرس مرده مانده، نگهبان باید پاکش کند؛ اگر نه سرویس را یک‌بار ری‌استارت کنید.
2. `khaymali pool status` — یکی `drain` یا `standby` نمانده؟
3. `journalctl -u khaymali-exit -n 50` — `allow` کلید عمومی Entry را دارد؟
4. از ایران `nc -vz IP 443` و `nc -uvz IP 4440`. پورت بسته یعنی حامل را عوض کنید نه تنظیم پول را.
5. `timedatectl` دو طرف. اختلاف بیش از حدود ۲ دقیقه هندشیک را می‌کشد.
6. MTU: اگر فقط سایت‌های بزرگ گیر می‌کنند `--camo-pad` را کم کنید و در TUN مقدار `--mtu` را ببرید پایین.
7. `khaymali diagnose "reset after handshake"` برای یک حدس آفلاین از روی متن علامت.

کارهایی که تنظیم «پیشرفته» نیستند و امنیت را سوراخ می‌کنند: `--allow-private` بی‌دلیل، SOCKS روی `0.0.0.0`، metrics روی `0.0.0.0`، NLP active بدون نگاه به لاگ، و گذاشتن کلید در یونیت systemd به‌صورت آرگومان (در `ps` دیده می‌شود). کلید را فقط در `EnvironmentFile` با مجوز ۶۰۰ بگذارید.
