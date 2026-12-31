# Panduan Rilis & Strategi Code Signing

## 1. Strategi Penandatanganan Kode (SmartScreen)
Windows Defender SmartScreen menampilkan peringatan untuk executable baru yang belum memiliki reputasi tanda tangan. Opsi resmi yang direkomendasikan:
1. **SignPath Foundation (Gratis untuk OSS):** Cocok untuk repositori publik open-source dengan CI GitHub Actions yang transparan.
2. **Azure Trusted Signing:** Penandatanganan cloud terjangkau untuk rilis independen berbasis identitas terverifikasi.
3. **Microsoft Store (MSIX):** Distribusi terpercaya tanpa peringatan SmartScreen serta pembaruan otomatis.

## 2. Checklist Rilis v1.0
- [ ] `npm --prefix apps/pet-settings run build` PASS
- [ ] `cargo clippy --workspace -- -D warnings` PASS
- [ ] `cargo test --workspace` PASS
- [ ] Release `--smoke-test` PASS (`gdi_delta == 0`, `user_handles_delta == 0`)
- [ ] Bundel `assets/default-pet/noctis.petpack` dan `assets/packs/selene.petpack` di samping `pet-daemon.exe` (`<release_dir>/assets/...`)
- [ ] `scripts/soak_test.ps1 -DurationMinutes 720` PASS (uji 12 jam pra-rilis publik)
- [ ] Perbarui `hash` / `InstallerSha256` di `packaging/scoop/noctis.json` dan `packaging/winget/Noctis.yaml`
- [ ] Lampirkan `CHECKSUMS.txt` (SHA-256) pada GitHub Release
