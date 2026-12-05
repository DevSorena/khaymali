# معماری هسته تطبیقی اوج — Khaymali v0.36.0 (Adaptive Apex)

نسخه `v0.36.0` هسته **خیمالی** را از یک تونل‌ساز تطبیقی (Adaptive Core در v0.35) به یک سیستم **مقاوم در برابر DPI مبتنی بر یادگیری ماشین، اینترنت طبقاتی/Allowlist و قطعی‌های بین‌الملل** ارتقا می‌دهد. تمامی ۱۱ ماژول جدید بدون افزودن هیچ وابستگی جدیدی به `Cargo.toml` پیاده‌سازی و در `src/brain.rs` (فایل اتمیک `.brain`) یکپارچه شده‌اند.

---

## ۱. لایه انتقال و ضدتشخیص (Transport & Stealth)

* **`src/phantom_split.rs` — Phantom-Split (جداسازی کامل رفت و برگشت):**
  جریان Uplink و Downlink را زیر `mux.rs` / `hydra.rs` کاملاً جدا می‌کند تا تحلیل‌گرهای ترافیک ML نتوانند الگوی پینگ‌پونگ را روی یک 5-tuple همبسته کنند. هر دو سر با توکن ۱۶ بایتی `HMAC-SHA256` (`SplitToken`) مشتق از راز نشست Noise به هم متصل می‌شوند و با چرخش مستقل بایت-محور کار می‌کنند.
* **`src/ghost_tcp.rs` — Ghost-TCP (دیسینک پس از هندشیک با کالیبراسیون TTL):**
  ابتدا هندشیک سه‌طرفه واقعی سیستم‌عامل را برای عبور امن از Conntrack کامل می‌کند؛ سپس فاصله هاپ تا جعبه DPI (`H_DPI`) را برای هر رنج IP کالیبره کرده و بسته‌های دکوی با `TTL = H_DPI` یا چک‌سام عمداً خراب (در صورت وجود `CAP_NET_RAW`) ارسال می‌کند.
* **`src/mirage_edge.rs` — Mirage-Edge (`masque://` و `media://`):**
  پشتیبانی از کپسول‌های `MASQUE` (RFC 9298 با Varint استاندارد RFC 9000 برای HTTP/3 CONNECT-UDP) و فریم‌های `DTLS-SRTP / RTP` (Opus/VP8 با پیسینگ ۲۰ میلی‌ثانیه‌ای و تگ ۸۰ بیتی HMAC-SHA256) برای عبور از سناریوهای IP-Allowlist و CDN.
* **`src/chameleon.rs` — AnyTLS Padding Plan:**
  اضافه‌شدن `AnyTlsPaddingPlan` و `AnyTlsProfile` جهت پدینگ و برش هدفمند ۴ تا ۶ رکورد اول پس از هندشیک TLS بدون تحمیل سربار به ترافیک حجیم پایدار.

## ۲. لایه بقا در بلک‌اوت و اینترنت ملی (Blackout & Isolation)

* **`src/siphon.rs` — Siphon (توزیع سمبل‌های Fountain روی DNS Resolverهای داخلی):**
  سمبل‌های کد بدون‌نرخ `crate::fountain` را با کدگذاری Base32 و EDNS0 روی رکوردهای `TXT / AAAA / HTTPS (Type 65)` میان ۲۰ تا ۶۴ رزالور بازگشتی داخلی (با نرخ ۱ تا ۲ کوئری در ثانیه و قرنطینه خودکار رزالورهای مرده) پخش می‌کند. حتی با از کار افتادن نیمی از رزالورها، انتقال داده کامل می‌شود.
* **`src/dropbox.rs` — Drop-Box Control Plane:**
  استخراج و اعتبارسنجی Ed25519 توکن‌های کنترلی `kb2`، `kg1`، `kr1` و `ki1` جاسازی‌شده در سطوح مجاز (GitHub Releases، Gists، رجیستری بسته‌ها و DNS TXT).
* **`src/caravan.rs` — Blinded Domestic Rendezvous (`kr1`):**
  کشف همتاهای رله داخلی در شبکه ایزوله از طریق اسلات‌های ساعتی HMAC (`derive_rendezvous_slot`) و رکوردهای امضاشده `kr1`.
* **`src/mailbag.rs` — اولویت‌بندی QoS بسته‌ها (`KIND_EMERGENCY / INTERACTIVE / BULK`):**
  دسته‌بندی خودکار پیام‌های کنترلی و اضطراری (`ki1|`، `kb2|`، `SOS:`) تا در پنجره‌های کوتاه ارتباطی همیشه پیش از فایل‌های حجیم ارسال شوند.

## ۳. لایه هوشمندی، علیت و داوری (Adaptive Apex Brain)

* **`src/cusum.rs` — آشکارساز شکست ساختاری CUSUM / Page-Hinkley + Shadow Canary:**
  تشخیص افت ناگهانی Goodput، جهش RTT یا موج RST در کمتر از ۵ تیک، همراه با کَناری سایه برای رد تله‌های Greyhole (هندشیک موفق اما بدون انتقال داده واقعی) پیش از سوییچ گرم.
* **`src/world_oracle.rs` — مغز دوجهانی (Tri-Zone Oracle & Sunrise Sentinel):**
  تفکیک دقیق وضعیت شبکه داخلی، لبه‌های Allowlist و بین‌الملل (`InternationalDirect` / `TieredAllowlist` / `DomesticSurvival` / `FullIsolation` / `SunriseReentry`). در زمان قطعی بین‌الملل، حافظه بین‌الملل فریز می‌شود تا آمار بلک‌اوت آن را مسموم نکند و هنگام بازگشت اینترنت، ترافیک به‌صورت پلکانی (۱۵٪ → ۳۵٪ → ۶۵٪ → ۱۰۰٪) بازگردانده می‌شود.
* **`src/bandit.rs` — Censor-Aware Contextual Bandit:**
  انتخاب هوشمند حامل با پاداش بقا (Survival Reward) و جریمه سنگین برای تله‌های Greyhole و RST. امتیاز آن مستقیماً در `brain::carrier_bonus` اثر می‌گذارد.
* **`src/swarm_iq.rs` — هوش جمعی مقاوم در برابر بیزانس (`ki1` زیر ۲۵۶ بایت):**
  تبادل خلاصه وضعیت امضاشده با Ed25519 بین نودهای معتمد با حد نصاب (Quorum) برای جلوگیری از مسموم‌سازی توسط نودهای مخرب.
* **`src/causality.rs` — پروفایلر علیت ۸ بُعدی + Active-Probe Tainting:**
  تشخیص دقیق علت قطع جریان (فینگرپرینت First-Flight، سقف حجم، سقف زمان، سیاه‌چاله PMTU، یا پروب فعال) و ارائه اصلاح جراحی (`SurgicalFix`) همراه با آلوده‌سازی موقت SNI:Port پس از پروب فعال.
* **`src/arbitrator.rs` — داور یکپارچه Playbook + Tabu Rollback + بودجه Emission:**
  پیش‌ارزیابی دوقلوی دیجیتال (`twin_precheck`)، پنجره راستی‌آزمایی ۲۰ ثانیه‌ای با بازگشت خودکار (Rollback) و قرنطینه ۶۰۰ ثانیه‌ای (Tabu) برای پلی‌بوک‌های ناموفق، و محدودیت نرخ ارسال در حالت بلک‌اوت.

---

## دستورهای جدید CLI و منو در `v0.36.0`

```bash
# نمایش داشبورد کامل هسته Adaptive Apex
khaymali apex

# مدیریت استخر DNS Striping (Siphon)
khaymali siphon status
khaymali siphon zone s.example.org
khaymali siphon add 10.20.0.1:53 HTTPS 2

# بررسی برنامه دیسینک Ghost-TCP برای یک رنج IP
khaymali ghost-plan 203.0.0.0/16

# تست و بیلد روی سرور دارای Rust toolchain
cargo test --lib
cargo build --release
```
