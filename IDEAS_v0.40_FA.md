# Khaymali v0.40.0 — Vanguard Wave (موج پیشتاز)

> **وضعیت صادقانه:** این نسخه مانند v0.35–v0.39 در محیط بدون کامپایلر Rust ساخته شده و تمامی بررسی‌های ایستا (`check_balance.py` روی هر ۱۳۶ فایل `.rs`، `check_xrefs.py` و بازپخش منطقی پایتونی `check_logic_ports`, `v39`, `v40`) با موفقیت پاس شدند. روی سرور پیش از انتشار باینری اجرا کنید:
> `cargo test --locked --lib && cargo test --locked --test neg_security && cargo build --release --features full`

## ۱. ممیزی و مقاوم‌سازی پروتکل‌های موجود (Hardening Pass)

- **WebSocket / WSS (`src/ws_transport.rs`):** حذف کامل نشتی آشکار DPI (`/ws/tunnel` و هدر `X-Khaymali-Auth`) از مسیر ارسال؛ چرخش خودکار مسیرهای استاندارد وب (`/api/v2/stream`, `/realtime/events`, `/graphql`, `/socket.io/...`)، افزودن هدرهای مرورگر واقعی و پنهان‌کردن تگ HMAC درون زیرپروتکل استاندارد `Sec-WebSocket-Protocol: chat, sync.<tag>` (سرور برای سازگاری عقب‌رو همچنان هدر قدیمی را نیز می‌پذیرد) + ارتقای `ws://` به `connect_race`.
- **TLS Camo (`src/camo.rs`):** به‌روزرسانی اثرانگشت JA4 به Chrome 131+ با افزودن گروه پساکوانتومی `X25519MLKEM768 (0x11ec)` و کدپوینت جدید `ALPS_NEW (0x44cd)`.
- **Simorgh (`src/simorgh.rs`):** افزودن `TeleportSyncFrame::seal_v2 / open_v2` (۶۸ بایت، رمزنگاری کامل بدنه و حذف کامل Magic ثابت `KTP1` از روی سیم).
- **Sarab (`src/sarab.rs`):** تصادفی‌سازی ۶ بیت پایینی هدر `QuicShort` (`0x40 | (rng & 0x3F)` به جای `0x43` ثابت)، ماسک‌کردن طول بسته در `StunLike` با کلید CID + تراز ۴بایتی RFC 5389، و افزودن حالت سوم `CoverHeaderMode::Dtls13AppData`.
- **Ktunnel (`src/ktunnel.rs`):** دیال موازی ساب‌فلوها با `connect_race` و فاصلهٔ تصادفی `15..75ms` (به جای اتصال سریالی) + فعال‌سازی پدینگ تصادفی `0..48B` روی رکوردهای کوچک.
- **SBS-X (`src/sbsx.rs`):** پشتیبانی شفاف از پیشوند ضد-آنتروپی `entropy_guard` (`KHAYMALI_SBSX_CLOAK=on`) بدون شکستن سازگاری با نسخه‌های قبلی.
- **Cargo (`Cargo.toml`):** فعال‌سازی `fountain-carrier` (`fnt://`) درون فیچر `full`.

## ۲. سه پروتکل کاملاً جدید (اختصاصی، با درایور کامل Client/Listener)

1. **ZALZAL (`zalzal://` — `src/zalzal.rs`, `--zalzal-listen`):**
   - پروتکل درهم‌تنیدهٔ چندمسیره مبتنی بر کدینگ شبکهٔ `GF(256)` RLNC (چندجمله‌ای مولد `0x11d`).
   - ارسال شردهای سیستماتیک + شردهای ترمیمی کدشده روی چندین مسیر همزمان (`zalzal://PRIMARY:PORT+SECONDARY:PORT`)؛ دریافت هر $K$ شرد مستقل خطی از هر ترکیبی از مسیرها داده را با `0-RTT` بازسازی می‌کند.
   - صفر بایت ثابت روی سیم + پوشش پیش‌فرض ضد-آنتروپی `entropy_guard` (`KHAYMALI_ZALZAL_CLOAK`, پیش‌فرض روشن).
2. **SHABNAM (`shabnam://` — `src/shabnam.rs`, `--shabnam-listen`):**
   - پروتکل بی‌هندشیک `0-RTT` (بدون الگوی `SYN`/`HELLO`) با کلیدهای چرخشی ۳۰ ثانیه‌ای (`±1 epoch`) و کش ضد-Replay.
   - سه پوشش بومی ضد-DPI قابل انتخاب با URI (`?cloak=quic|rtp|dns`): هدر کوتاه تصادفی QUIC، هدر معتبر RTP Opus (`PT=111`) برای شبکه‌های باز VoIP، و هدر DNS EDNS با QNAME کم‌آنتروپی.
   - پشتیبانی از **Blind-Drop `ReturnTicket`** (`&ret=IP:PORT`) برای جداسازی کامل مسیر رفت و برگشت و شکستن همبستگی ML + سکوت مطلق در برابر پروب فعال.
3. **SANGAR (`sangar://` — `src/sangar.rs`, `--sangar-listen`):**
   - پروتکل TCP-443 مقاوم در برابر **گیوتین جریان (Flow Guillotine)** و طبقه‌بندهای ML.
   - ترکیب Camo TLS 1.3 (پروفایل Chrome 131+)، شکل‌دهندهٔ زنجیره مارکوف ۳حالتهٔ وب (`HtmlBurst` / `AssetStream` / `UserThink`)، نگهبان چرخش جریان (`BatonRotationGuard` با سقف تصادفی ۴ تا ۹ مگابایت و عمر امن `Burn-Clock`) و توکن باتون ۶۸ بایتی کاملاً رمزنگاری‌شده بدون Magic.

## ۳. ارتقای هستهٔ هوش یادگیری و اتوپایلت (`src/regime_fsm.rs`, `brain.rs`, `autopilot.rs`)

- **ماشین حالت ۶گانهٔ رژیم سانسور (`VanguardRegime`):** تشخیص خودکار `Normal`, `BurstLoss`, `UdpThrottle`, `FlowGuillotine`, `EntropyOrProbeWall`, `NearBlackout` با هیسترزیس نامتقارن (تشدید فوری در بلک‌اوت/دیوار آنتروپی، ۲ تیک تأیید برای بازگشت).
- **یادگیرندهٔ زمینه‌ای ۶بعدی (`ContextualArm`):** یادگیری وزن کریرها بر حسب ساعت روز (`sin/cos`)، سلامت UDP، لاس، Brownout و تورم RTT با فراموشی نمایی ($\gamma = 0.96$) و **قفل خودکار یادگیری در `NearBlackout`** برای جلوگیری از آلوده‌شدن حافظهٔ Brain.
- **امتیازدهندهٔ `MiniGoodputProbe`:** شکستن تلهٔ «پینگ سریع ولی سرعت خفه» با وزن‌دهی به Goodput واقعی و پاداش تنوع خانواده‌ای (`entangled-rlnc`, `asymmetric`, `baton-tls`).
- **ذخیره‌سازی و CLI:** بخش جدید `## vanguard` در فایل Brain، دستور جدید `khaymali vanguard` و خروجی یکپارچه در `khaymali omega`. فعال‌سازی در `auto://` از طریق `KHAYMALI_AUTO_VANGUARD=on`.
