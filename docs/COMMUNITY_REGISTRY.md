# Panduan Community Registry (`registry.json`)

Noctis mendukung katalog karakter komunitas berbasis **HTTPS-only** dengan verifikasi **SHA-256 byte-for-byte** sebelum arsip `.petpack` masuk ke *6-layer security sandbox*.

## 1. Menyiapkan Repo Packs
1. Buat repositori GitHub publik (mis. `NaufalSaputraa/noctis-packs`).
2. Simpan file `.petpack` yang sudah lolos uji di folder `packs/`.
3. Jalankan skrip generator registry untuk menghitung hash SHA-256 asli dan membaca metadata `manifest.toml`:

```powershell
python scripts/generate_registry.py `
  --packs-dir packs `
  --base-url https://raw.githubusercontent.com/NaufalSaputraa/noctis-packs/main/packs `
  --tags Cute `
  --out registry.json
```

## 2. Format `registry.json`
Setiap entri mendukung field opsional `tags`, `pose_count`, dan `size_kb` agar kotak pencarian dan filter tag di tab **Wardrobe & Roster → Explore Community Packs** berfungsi rapi:

```json
{
  "schema_version": 1,
  "packs": [
    {
      "id": "my-pet",
      "name": "My Pet",
      "author": "your-github",
      "version": "1.0.0",
      "description": "Deskripsi singkat karakter.",
      "accent_hex": "#6366F1",
      "tags": ["Cute", "Pixel"],
      "pose_count": 12,
      "size_kb": 420,
      "download_url": "https://raw.githubusercontent.com/NaufalSaputraa/noctis-packs/main/packs/my-pet.petpack",
      "sha256": "<64-char-hex-sha256>"
    }
  ]
}
```

## 3. Guardrail Keamanan
- **HTTPS-only:** URL `http://`, `file://`, `localhost`, dan IP lokal selalu ditolak.
- **SHA-256 wajib cocok:** Jika hash berbeda satu byte saja, file sementara langsung dihapus sebelum menyentuh sandbox loader.
- **Impor Shimeji `.zip`:** File Shimeji dari web dapat langsung di-*drag-and-drop* di Wardrobe; hanya `shime1.png`–`shime46.png` dan XML yang lolos `roxmltree` anti-XXE yang diekstrak menjadi `.petpack` aman (file `.jar`/eksekutabel diabaikan).
