# گزارش ممیزی v0.41.0

دامنه: ۱۳۸ فایل `.rs` (≈۷۱ هزار خط). **نه** خوانش خط‌به‌خط همه‌چیز؛ روش: (۱) اسکنر ایستا برای الگوهای panic
(`scripts/audit_hot_paths.py` — چون `panic = "abort"` یک panic کل تونل را می‌کشد)، (۲) بازبینی دستی هر
`unwrap/expect` مشکوک روی مسیر شبکه، (۳) بازبینی عمیق منطق SHABNAM، ZALZAL، SBS-X (بخش retransmit)،
ktunnel (handshake)، transport/exit/autopilot/registry.

## پایدار بودن در برابر panic
۴۱ `unwrap` و ۴۳ `expect` در کد غیرتستی. همه بررسی شدند؛ بیشتر `Hmac::new_from_slice().expect` (بی‌خطر) و بقیه
با guard قبلی محافظت شده‌اند (health، pool، cluster_lb، intelligence، sbsx، zalzal، ktunnel، recovery، main).
**هیچ panic قابل‌تحریک از راه دور پیدا نشد.** (آیتم ۴ در `PROJECT_MEMORY` بسته شد.)

## باگ‌ها/ضعف‌های واقعی پیداشده و اصلاح‌شده
| # | یافته | اصلاح |
|---|-------|-------|
| 1 | `sarab://` در registry/autopilot/TUI تبلیغ می‌شد ولی کریر نداشت | کریر کامل (`sarab.rs`) |
| 2 | registry، کریرهای غیرقابل‌dial (baran, kavir, simorgh, fhss…) را «توصیه» می‌کرد | `is_dialable()` + `select_top_n_dialable` در خروجی کاربر |
| 3 | SHABNAM: بستهٔ DATA تکراری ACK نمی‌شد ⇒ با گم‌شدن ACK و پنجرهٔ پر، فرستنده در سکوت تکرار می‌کرد تا session بمیرد | ACK همیشگی (shabnam، sarab) |
| 4 | SHABNAM: replay-cache با `clear()` هر ۱۶k بسته؛ بعد از آن بسته‌های پنجرهٔ معتبر قابل replay بودند (و گیرنده آدرس پاسخ را از آخرین بستهٔ احرازشده می‌گیرد) | `replay_guard.rs`: کلید به epoch، حذف فقط epochهای خارج پنجره |
| 5 | تایمر retransmit ثابت (220ms شبنم/۱۶۰ms زلزال) و مرگ نشست بعد از ≈۴ ثانیه سکوت؛ `rtt_est.rs` (RFC 6298) در کل پروژه هیچ فراخواننده نداشت | `RttEstimator` در shabnam، zalzal، sarab، badsaba؛ Karn؛ backoff نمایی ⇒ تحمل سکوت ≈۲۵–۳۵ ثانیه |
| 6 | `Instant::now() - Duration` (در کد جدید خودم) می‌تواند در ثانیه‌های اول بوت panic کند | `checked_sub` |
| 7 | `InternationalBlackout` در `apply_countermeasures` هیچ واکنشی نداشت | prior برای BADSABA |

## یافته‌هایی که اصلاح **نشدند** (باید بدانید)
- SHABNAM: `&ret=IP:PORT` به مقصدی غیر از سوکت کلاینت عملاً کار نمی‌کند (کلاینت فقط روی همان سوکت گوش می‌دهد).
- SHABNAM/ZALZAL/SARAB: `write_all` به برنامه داخل `select!` است؛ مصرف‌کنندهٔ کند می‌تواند ACK/tick را متوقف کند.
- هیچ کنترل ازدحام ندارند (پنجرهٔ ثابت ۹۶ بسته/۱۶ نسل).
- `censor.rs` برای کریرهایی که dial ندارند هم outcome «مثبت» مصنوعی ثبت می‌کند (prior، نه شواهد).
- ناسازگاری مستند: `RELEASE_STATUS` (قبلی) می‌گفت COMPILED & VERIFIED ولی `IDEAS_v0.40_FA.md` می‌گفت بدون کامپایلر.
- ویژگی RTP در SHABNAM: SSRC هر ۳۰ ثانیه عوض می‌شود (در RTP واقعی ثابت است) — اثرانگشت احتمالی.

## بررسی‌هایی که اجرا شد
`check_balance` (۱۳۸ فایل)، `check_xrefs`، `check_logic_ports` + v39 + v40 + **v41** (SARAB+BADSABA)، `bash -n` و parse پایتون
برای manager/tui. **اجرا نشد:** `cargo build/test` (کامپایلر در دسترس نبود).
