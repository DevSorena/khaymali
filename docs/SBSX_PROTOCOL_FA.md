# پروتکل SBS-X (Slotted Burst Side-by-Side eXtreme) — نسخه v0.25

پروتکل **SBS-X** یک لایه انتقال بومی و بدون وابستگی اضافی برای پروژه `khaymali` است که برای **شبکه‌های رادیویی پرنویز (WISP، لینک‌های P2P، مودم‌های RF/SSB/LoRa)** و **شرایط فیلترینگ فوق‌شدید (DPI، پکت‌لاس عمدی، قطعی مقطعی)** طراحی شده است.

## ویژگی‌های هسته SBS-X (`src/sbsx.rs`)

1. **کدک تصحیح خطای پیشرو Cauchy Reed-Solomon روی GF(2^8):**
   * هر رگبار شامل `K` شارد داده و `M` شارد افزونگی است و گیرنده با دریافت هر `K` شارد دلخواه از `K+M` شارد، کل رگبار را بدون بازارسال در 0-RTT بازسازی می‌کند (با مسیر سریع XOR برای حالت `M=1`).
2. **فریم‌بندی بدون فینگرپرینت (Zero-Fingerprint Wire Format):**
   * هیچ بایت ثابتی روی خط وجود ندارد (`4B WireSalt` تصادفی + ماسک `SessionId` با جست‌وجوی $O(1)$ + رمزنگاری `SHA256-CTR` + `Padding` تصادفی + `Preflight Junk` + `Encrypt-then-MAC` 16 بایتی + پنجره ضد بازپخش ۶۴ رگباری با ایمنی سرریز ۲۴ بیتی).
3. **ارسال موازی Side-by-Side و Failover خودکار:**
   * با فرمت آدرس `sbsx://PRIMARY_IP:PORT+SECONDARY_IP:PORT` شاردهای داده روی مسیر اصلی و شاردهای پاریتی RS-FEC همزمان روی مسیر دوم ارسال می‌شوند (`CrossPathParity`) یا بسته‌های حیاتی روی هر دو مسیر تکرار می‌شوند (`DuplicateCritical`). هنگام بازارسال، بسته به‌صورت خودکار از هر دو مسیر ارسال می‌شود.
4. **پروفایل رادیویی باندباریک (RF / SSB / LoRa) + فریم‌بندی KISS:**
   * هدر فوق‌فشرده ۸ بایتی + تگ ۸ بایتی (`seal_rf_frame` / `open_rf_frame`)، فریم‌بندی استاندارد سریال `KISS` (`encode_kiss` / `decode_kiss`) و صف نیمه‌دوطرفه `HalfDuplexTurnQueue` برای مودم‌های RF/SDR.
5. **بهینه‌سازی عملکرد هسته:**
   * تنظیم خودکار بافر کرنل UDP روی 4 MiB از طریق `socket2`، محاسبه RTO تطبیقی بر اساس `ewma_rtt` و `ewma_jitter` واقعی، پینگ Keepalive برای زنده نگه داشتن NAT، و سقف حافظه برای بافر بازسازی و مرتب‌سازی.
6. **اتصال کامل به `auto://`، اتوپایلت، هوش و یادگیری تانل:**
   * **کانکشن خودکار (`auto://`):** SBS-X در کنار `udp`، `ktunnel`، `wss` و `tcp` با رتبه‌بندی زنده (`transport_rank`) و ثبت نتیجه در هسته یادگیری آنلاین (`TransportRegistry::record_outcome`) شرکت می‌کند.
   * **اتوپایلت (`src/autopilot.rs`):** پشتیبانی از `sbsx://` همراه با ذخیره ماندگار تعداد بردهای بازیابی هر حامل (`carrier_wins` با فرمت `W|<carrier>|<count>`) برای اولویت‌دهی هوشمند.
   * **هوش تانل (`src/intelligence.rs` / `src/recovery.rs` / `src/live_ops.rs`):** انتقال بدون قفل فشار سانسور و پکت‌لاس به نشست‌های فعال SBS-X بدون قطع تانل، یادگیری آنلاین `(K, M, MTU)` برای هر Peer و نمایش وضعیت زنده در `render_brief`.
   * **PathTest و منو:** اضافه شدن `OFF_SBSX` به `pathtest`، پشتیبانی `khaymali:sbsx` در `carrier_swap` و اضافه شدن گزینه ۱۳ (`SBS-X Radio / Stealth`) در منوی `khaymali-manager`.

## متغیرهای محیطی و اجرا

| متغیر | مقادیر | توضیح |
| :--- | :--- | :--- |
| `KHAYMALI_SBSX_PROFILE` | `wisp` \| `stealth` \| `rf` \| `blackout` | انتخاب پروفایل رادیویی/ضد فیلترینگ |
| `KHAYMALI_SBSX_POLICY` | `parity` \| `duplicate` \| `single` | سیاست توزیع Side-by-Side |
| `KHAYMALI_SBSX_JUNK` | `0..12` | تعداد بسته‌های Junk پیش از هندشیک |

### بررسی و بیلد با Rust (`--locked`)
```bash
cargo test --locked --lib sbsx
cargo test --locked --lib transport_engine
cargo test --locked --lib transport_rank
cargo test --locked --lib autopilot
cargo build --release --locked
```

> توجه: تغییرات این نسخه در محیطی بدون کامپایلر `rustc` اعمال شده و از نظر ساختاری، تراز بلوک‌ها، انطباق نوع‌ها و تست‌های اسکریپت (`tests/manager.sh`) بررسی شده است؛ پیش از استقرار روی سرور تولیدی اجرای `cargo test --locked --lib` توصیه می‌شود.

---

## ارتقاهای نسخه v0.26 (امنیت، هوش، استتار و E2E)

1. **امضای کلید عمومی Ed25519 (RFC 8032 خالص) در `bootstrap.rs` (`src/ed25519.rs`):**
   * فرمت جدید `kb2|ts|exits|ed25519_sig_hex` بدون هیچ وابستگی جدید در `Cargo.toml` (کاملاً `--locked`). کلاینت فقط کلید عمومی ۳۲ بایتی را نگه می‌دارد (`KHAYMALI_BOOTSTRAP_PUBKEY` یا `--pubkey`) و استخراج باینری امکان جعل بسته را نمی‌دهد.
   * دستورهای جدید: `khaymali bootstrap-keygen` و `khaymali bootstrap-sign --ed25519 <SEED_HEX> <EXITS>`.
2. **رفع باگ IPv6 در `bootstrap.rs`:**
   * تابع `format_dns_resolver` آدرس‌های IPv6 بدون براکت (مثل `::1` یا `2606:4700:4700::1111`) و براکت‌دار بدون پورت (`[::1]`) را دقیقاً به `[addr]:53` تبدیل می‌کند.
3. **چاف غیرقابل شمارش و غیریکنواخت در `camo.rs`:**
   * حذف سقف ثابت `MAX_IDLE_CHAFF = 6`؛ در هر بازه بیکاری سقف تصادفی جدید (`3..=10` در Light، `4..=12` در Heavy) با توزیع فاصله نمایی (Heavy-Tailed Exponential) و اندازه دووجهی انتخاب می‌شود.
4. **حذف هوشمند LRU + خروجی Grafana در `transport_rank.rs` و `stats.rs`:**
   * در سرریز ۵۱۲ ورودی، به‌جای `clear()` کامل، ۱۲.۵٪ قدیمی‌ترین ورودی‌ها (LRU بر اساس زمان آخرین به‌روزرسانی) حذف می‌شوند تا تاریخچه exitهای فعال حفظ شود.
   * اکسپورت متریک‌های `khaymali_transport_rank_score{carrier=...}` و `khaymali_transport_rank_ok_ratio{carrier=...}` در `/metrics` و افزودن پنل‌های ۶ و ۷ در `deploy/grafana/khaymali-dashboard.json`.
5. **اتصال متقابل `predict` ↔ `transport_rank`:**
   * ثبت ماندگار حامل‌های جان‌به‌دربرده در قطعی‌ها (`S|<carrier>|<count>`) و اعمال بوست امتیاز موقت (تا `+18`) برای آن‌ها هنگام فعال شدن پنجره `predict::prewarm_active()`.
6. **پشتیبانی `KHAYMALI_STEALTH_IDLE` در حالت `--mux` (`src/mux.rs` و `src/entry.rs`):**
   * بستن امن و فوری `MuxCarrier`های کاملاً بیکار (صفر استریم فعال، صفر هندشیک معلق و صفر نشست قابل بازیابی)، توقف `MuxPool::warm` در حالت سکوت و بیدار شدن خودکار با ترافیک SOCKS یا Port Forward.
7. **تقویت هوش تانل (`src/intelligence.rs`):**
   * افزودن آشکارساز رانش CUSUM به `PredictiveEngine` برای کشف سریع‌تر افت‌های پله‌ای + یادگیرنده زمینه‌ای UCB1 (`CarrierBandit`) برای انتخاب بهترین حامل در هر رژیم شبکه (`Normal`/`Watch`/`Degraded`/`Critical`).
8. **تست یکپارچه E2E (`tests/v26_e2e.rs`):**
   * اجرای کل مجموعه تست روی سیستم دارای Rust:
     ```bash
     cargo test --locked --lib
     cargo test --locked --test v26_e2e
     ```

---

## ارتقاهای نسخه v0.27 (پالایش شبکه و تشخیص فیلترینگ + اعلان زنده تلگرام + بهینه‌سازی هسته)

1. **موتور پالایش شبکه و تشخیص نوع فیلترینگ (`src/censor.rs`):**
   * تشخیص ۹ وضعیت دقیق شبکه و فیلترینگ با درصد اطمینان و شواهد عددی:
     `Clean`، `InternationalBlackout` (قطع بین‌الملل)، `TcpRstInjection` (تزریق RST توسط DPI)، `SniTlsBlocking` (بلاک SNI/TLS)، `UdpThrottlingOrDrop` (محدودسازی/دراپ UDP)، `PmtuFragmentBlackhole` (سیاه‌چاله PMTU)، `RadioBurstFading` (فیدینگ رادیویی)، `BandwidthThrottle` (محدودسازی سرعت) و `RouteFlapOrHijack` (ناپایداری مسیر).
   * هیسترزیس ضدخطا (تأیید دو تیک متوالی؛ و اعلام فوری در قطع سراسری بین‌الملل یا RST شدید)، کول‌داون قابل تنظیم (`KHAYMALI_CENSOR_ALERT_COOLDOWN_SECS`، پیش‌فرض ۳۰۰ ثانیه)، ثبت تاریخچه ۲۰ تغییر اخیر و اعمال خودکار اقدام متقابل روی `TransportRegistry` و `SBS-X`.
2. **اعلان فوری در تلگرام و دستورات جدید بات (`src/live_ops.rs`، `src/tgbot.rs`، `src/alerts.rs`، `src/control.rs`):**
   * بررسی پالایش شبکه هر ۳۰ ثانیه در `live_ops` و ارسال فوری پیام فارسی+انگلیسی به تلگرام هنگام تغییر وضعیت فیلترینگ یا بازگشت شبکه به حالت عادی (از طریق `Alerts::send_urgent` با برش امن زیر ۳۸۰۰ کاراکتر و ضدتکرار ۳۰ ثانیه‌ای).
   * دستورات جدید بات تلگرام: `/censor` (یا `/filter`) برای گزارش زنده نوع فیلترینگ و تاریخچه تغییرات، `/intel` برای گزارش کامل هوش و یادگیری، و `/sbsx` برای آمار زنده RS-FEC و Side-by-Side.
   * **رفع باگ حیاتی بات تلگرام در شبکه فیلترشده:** اضافه شدن پشتیبانی پروکسی SOCKS5/HTTP به `tgbot` (`--proxy` / `KHAYMALI_TG_PROXY`) و انتقال توکن بات از خط فرمان به `EnvironmentFile` در `khaymali-manager`.
3. **بهینه‌سازی هسته SBS-X (`src/sbsx.rs`):**
   * جدول ضرب ازپیش‌محاسبه‌شده ۶۴ کیلوبایتی `GF(2^8)` برای حلقه بدون شرط (Branchless) کدگذاری و بازیابی سریع‌تر Cauchy Reed-Solomon.
   * **رفع باگ هندشیک دومسیره:** رقابت همزمان `tokio::select!` روی هر دو سوکت اصلی و پشتیبان هنگام هندشیک `sbsx://P1+P2` تا حتی در صورت مسدود بودن مسیر اول، مسیر دوم اتصال را فوراً نجات دهد.
4. **متریک‌های جدید Grafana + تست یکپارچه `tests/v27_forensics_e2e.rs`:**
   * افزودن پنل ۸ (*Network Censorship & Filtering Forensics*) به داشبورد Grafana و پوشش کامل E2E.

---

## ارتقاهای نسخه v0.28 (بازطراحی کامل منوی اصلی، داشبورد TUI و اتصال ۱۰۰٪ قابلیت‌ها به سرویس)

1. **منوی اصلی جدید و دسته‌بندی‌شده (`scripts/khaymali-manager` v0.28.0):**
   * نوار وضعیت زنده (Status Strip) با نمایش همزمان وضعیت سرویس‌ها (`exit`, `entry`, `bridge`, `tgbot`)، بج زنده پالایش فیلترینگ (`[CLEAN]`, `[DPI-RST]`, `[UDP-DROP]`, `[BLACKOUT]`, ...) و خلاصه قابلیت‌های فعال (`sbsx`, `pad`, `stealth`, `predict`, `ap`, `tg-alert`).
   * منوی اصلی ۳ بخشی: **راه‌اندازی و عیب‌یابی سریع**، **رادیویی / ضد فیلترینگ / هوش** (شامل زیرمنوهای جدید `SBS-X Radio / Stealth`، `Forensics & Telegram` و `Intelligence & Stealth`) و **عملیات و نگهداری**.
   * **تنظیم یک‌کلیکی (One-Click Presets):** سه پروفایل آماده (`Hostile Iran`، `Radio/WISP High-Loss` و `Low-Profile Stealth`) برای پیکربندی همزمان SBS-X، اتوپایلت، Predict، چاف و Stealth Idle.
   * **اتصال کامل تمام متغیرها و فلگ‌ها به `write_unit`:** شامل `--autopilot`، `--ap-carriers`، `--sbsx-listen`/`--udp-listen`/`--wss-listen`/`--ktunnel-listen`، `--mux-carriers`، `--pool-mode`، پدینگ متغیر، Stealth Idle، Predict، Ed25519 `kb2` و توکن‌های امن تلگرام داخل فایل `0600` (بدون نشت در `ps`).
   * **رفع باگ جداسازی محیط نقش‌ها در `write_unit`:** اجرای `write_unit` در ساب‌شل تا متغیرهای `exit.conf` و `entry.conf` روی سرورهای دونقشه با هم تداخل نکنند.
2. **داشبورد زنده جدید (`scripts/khaymali-tui`):**
   * افزودن تب پنجم **`FORENSICS & SBS-X`** با نمایش زنده وضعیت پالایش فیلترینگ، آمار RS-FEC و Cross-Path، نمودار میله‌ای امتیاز `transport_rank` برای هر حامل و وضعیت `predict` و `stealth_idle`.
   * نمایش بج زنده `NET:<REGIME>` در نوار بالای TUI و میانبرهای جدید نوار کناری (`SBS-X & Radio`، `Forensics & TG`، `Intel & Stealth`).
3. **منوی داخلی Rust (`khaymali tunnels` در `src/ltm/menu.rs`):**
   * افزودن گزینه‌های ۱۰ تا ۱۲ برای مشاهده لیست کامل ترنسپورت‌ها و SBS-X، وضعیت زنده `CensorMonitor` و تولید جفت‌کلید Ed25519 (`kb2`).


---

## FNT — حامل چشمه‌ای (Fountain) و ابزارهای جدید لایه پکت

* **`fnt://HOST:PORT`** (`--features fountain-carrier`): کد چشمه‌ای بدون نرخ ثابت. برخلاف RS ثابت `(K,M)` در SBS-X، گیرنده با هر `K+۲` سمبل دلخواه نسل را بازسازی می‌کند؛ مناسب ۴۰–۷۰٪ پکت‌لاس، فیدینگ و مسیر برگشتی که بیشتر ackها را گم می‌کند. اجرا روی Exit: `KHAYMALI_FNT_LISTEN=0.0.0.0:PORT`.
* `interleave.rs` (پخش رگبار روی چند رگبار)، `ge_model.rs` (مدل گیلبرت + برنامه‌ریز FEC دقیق)، `pmtu_probe.rs`، `sack.rs` (SACK بازه‌ای)، `rtt_est.rs` (RTO/TLP/hedge)، `probe_guard.rs` (سپر ضد اسکن/فلود، فعال در listener).
* تست: `cargo test --locked --lib fountain interleave ge_model pmtu_probe probe_guard sack rtt_est`
