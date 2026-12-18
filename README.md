# AlpSnip

Windows'un Print Screen / Ekran Alıntısı Aracı'nın yerine geçen, Rust ile yazılmış hızlı ekran görüntüsü aracı.
Asıl amaç: **oyunların içinde PrtSc'ye basınca gerçekten çalışması.**

## Kısayollar
| Tuş | Davranış |
|---|---|
| `PrtSc` | Tam ekran oyun/uygulama varsa o ekranı **anında** yakalar (katman yok, odak değişmez). Değilse bölge seçim katmanı açılır. |
| `Shift+PrtSc` | Her zaman bölge seçim katmanı |
| `Ctrl+PrtSc` | Bulunduğunuz monitörün tamamı, anında |
| `Alt+PrtSc` | Aktif pencere, anında (DWM çerçevesi, gölgesiz) |

Bölge katmanında: sürükle = bölge, tek tık = imlecin altındaki pencere, sağ tık / Enter = tüm monitör, Esc = iptal.
Çıktı: `Resimler\Ekran Görüntüleri\AlpSnip_YYYY-MM-DD_HH-MM-SS.png`, panoya DIBV5 + "PNG" olarak kopyalanır (Discord, WhatsApp, Paint'e yapıştırılabilir), bildirim tıklanınca görsel açılır.

## Nasıl çalışır
- `WH_KEYBOARD_LL` kancası ayrı, yüksek öncelikli iş parçacığında; geri çağrım yalnızca kanala mesaj atar (bloklamaz). Kanca 30 sn'de bir yenilenir.
- Yakalama zinciri (siyah/başarısız karede otomatik geri dönüş): Windows.Graphics.Capture -> DXGI Desktop Duplication -> GDI BitBlt. HDR (FP16) kareler sRGB'ye tonlanır. D3D aygıtı önbelleklenir (ısınmış yakalama ~25 ms).
- Ham Win32 + GDI, GUI çatısı yok. Boşta RAM çalışma kümesi birkaç MB'a indirilir.
- Yönetici olarak çalışan oyunlarda normal kanca tuşları göremez (UIPI). Tepsi menüsündeki **Yönetici yetkisiyle başlat** seçeneği oturum açılışında en yüksek yetkiyle çalışan görev kurar (bir kez UAC onayı).

## Tepsi menüsü
Ekran görüntüsü al (bölge) - Klasörü aç - Ses efekti - Windows'un PrtSc ayarını devre dışı bırak - Başlangıçta çalıştır - Yönetici yetkisiyle başlat - Güncellemeleri denetle - Sürüm - Çıkış.
Ayarlar: `%LOCALAPPDATA%\AlpSnip\settings.json`. Günlük: `%LOCALAPPDATA%\AlpEcosystem\logs\AlpSnip\app.log`.

## Komut satırı
```
AlpSnip.exe --version
AlpSnip.exe --install                 # başlangıca ekle, Windows PrtSc eşlemesini kapat, başlat
AlpSnip.exe --uninstall               # başlangıcı/görevi sil, Windows PrtSc ayarını geri yükle
AlpSnip.exe --capture-full out.png    # birincil monitörü yakala, arka ucu ve süreyi yaz
AlpSnip.exe --capture-test KLASOR     # her monitörde her arka ucu dene, rapor yaz
```
Test için `ALPSNIP_TEST=1` sistem ayarlarına (kayıt defteri/Run anahtarı) dokunmaz; `ALPSNIP_OUT=<klasör>` çıktı klasörünü değiştirir.

## Derleme
```
.\build.ps1                 # cargo build --release ve AlpSnip.exe'yi bu klasöre kopyalar
.\build.ps1 -Version 1.0.1  # Cargo.toml sürümünü günceller
```
Ortak kütüphane: `..\AlpEcosystem\Shared\alp_common_rs` (güncelleme, günlük, tepsi, bildirim, tek örnek).
Her sürümde sürüm numarasını en az +0.0.1 artırın (otomatik güncelleyici için).
