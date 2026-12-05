# معماری هسته تطبیقی اُمگا — Khaymali v0.38.0 (Adaptive Omega)

نسخه `v0.38.0` علاوه بر کامل‌کردن اتصال تمام ماژول‌های نسخه `v0.36.0` (Phantom-Split، Ghost-TCP، Mirage-Edge، Siphon، Drop-Box، CUSUM، Two-World Oracle، Contextual Bandit، Swarm-IQ، Causality و Arbitrator) به **اتوپایلوت، هسته و منوی تعاملی داخلی**، ۶ قابلیت کاملاً جدید مخصوص شرایط سخت، فیلترینگ مبتنی بر یادگیری ماشین و بلک‌اوت اضافه می‌کند — **بدون افزودن حتی یک Crate جدید به `Cargo.toml`**.

---

## ۱. شش قابلیت جدید نسخه `v0.38.0`

1. **`src/chrono_hop.rs` — Chrono-Hop (چرخش هماهنگ بدون سیگنالینگ)**
   محاسبه یکسان `(port, sni, profile_idx, token)` در دو سمت Entry و Exit بر پایه `HMAC-SHA256(secret, floor(unix_time / epoch))` با پنجره تحمل اختلاف ساعت `±1 epoch`.
2. **`src/spectral_shape.rs` — Spectral-Shape (ضد کلاسیفایر ML با تقلید توزیع آماری)**
   شکل‌دهی اندازه فریم‌ها و فاصله زمانی بین بسته‌ها (IAT) به الگوهای ترافیک مجاز (`WebH2`, `HlsVideo`, `WebRtcVoice`, `ApiTelemetry`) با کنترل دقیق سقف سربار Chaff (۰ تا ۳۰ درصد).
3. **`src/deadman_mesh.rs` — Deadman-Mesh (سوییچ اضطراری بلک‌اوت و بازگشت پلکانی Sunrise)**
   ترکیب وضعیت `WorldOracle`، خطاهای پی‌درپی محلی و اجماع امضاشده `Swarm-IQ` برای ورود خودکار به وضعیت `BlackoutSurvival`، قفل حافظه بین‌الملل جهت جلوگیری از مسمومیت یادگیری و بازگشت پلکانی (`15% -> 35% -> 65% -> 100%`).
4. **`src/decoy_replay.rs` — Active-Probe Poison & Decoy Twin**
   تشخیص بازپخش ClientHello و پروب‌های ناقص فعال، بازگرداندن پاسخ دکوی دقیق (`MirrorDecoyFin` یا `MirrorDecoyRstLinger0`)، قرنطینه رنج `/16` مهاجم و فعال‌سازی چرخش SNI/پورت.
5. **`src/covert_pulse.rs` — Covert-Pulse (کنترل‌پلین زیر ۹۶ بایت)**
   بسته‌بندی پیام‌های حیاتی کنترلی (تعویض Exit، همگام‌سازی Chrono-Hop، هشدار بلک‌اوت و آدرس Rendezvous) در فریم‌های احرازهویت‌شده حداکثر ۹۲ بایتی مقاوم در برابر Replay.
6. **`src/blackbox_flight.rs` — Flight-Recorder Blackbox & Zombie Watchdog**
   ثبت تمام تصمیم‌های اتوپایلوت، شوک‌های CUSUM، آزمون و Rollback پلی‌بوک‌ها در Ring-Buffer ماندگار ۱۲۸ رویدادی (`khaymali flight-report`) به همراه پاکسازی خودکار نشست‌های Zombie/Half-Open.

---

## ۲. ارتقای هسته، هوش، اتوپایلوت و منو

* اتصال مستقیم حلقه `autopilot::run` به `brain::omega_tick` با تله‌متری زنده RTT، Goodput، RST و Loss.
* شناسایی کامل پروتکل‌های `phantom://`، `ghost://`، `masque://`، `media://`، `siphon://` و `chrono://` در `carrier_of()` و `parse-join`.
* افزودن `MirageRegistry` پایدار در `Brain` و پلی‌بوک‌های `pb_chrono_stealth` و `pb_media_webrtc` در `Arbitrator`.
* اعمال بودجه کم‌انتشار (`emission_allow`) روی پروب‌های Spare و Canary در شرایط بلک‌اوت و بستن حلقه یادگیری `ContextualBandit` پس از هر سوییچ یا Flap.
* تبدیل `khaymali menu` به Fallback هوشمند روی **Control Center داخلی نسخه v0.38.0** با منوهای تعاملی مدیریت Autopilot/Playbook، پنل بلک‌اوت/Siphon/Mirage، پنل Stealth/Chrono/Spectral و جعبه سیاه Flight-Recorder.
