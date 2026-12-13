<p align="center">
  <img src="assets/logo.png" alt="Primatha CLI Logo" width="160" />
</p>

<h1 align="center">Primatha (<code>prmth</code>)</h1>

<p align="center">
  Minimalist, dark-theme agentic coding CLI built in Rust (<code>ratatui</code> + <code>crossterm</code>).
</p>

## Instalasi

### 1. npm (Linux, macOS, Windows)
```bash
npm install -g prmth
```
*(Atau langsung dari GitHub: `npm install -g github:primathaa/PRIMATHA-CLI`)*

### 2. curl (Linux & macOS)
```bash
curl -fsSL https://raw.githubusercontent.com/primathaa/PRIMATHA-CLI/main/install.sh | sh
```

### 3. PowerShell (Windows)
```powershell
irm https://raw.githubusercontent.com/primathaa/PRIMATHA-CLI/main/install.ps1 | iex
```

### 4. Cargo (dari source Rust)
```bash
cargo install --git https://github.com/primathaa/PRIMATHA-CLI
```

Setelah terinstall, jalankan dengan perintah:
```bash
prmth
# atau
primatha
```

---

## Fitur Utama

- **Built-in Craft, Anti-"AI Slop" UI/UX & Engineering Brain**: Intisari `ui-ux-pro-max`, `design-system` (3-layer tokens), `ui-styling`, dan disiplin arsitektur `mattpocock/skills` tertanam langsung di inti sistem `prmth` (aktif otomatis di setiap sesi tanpa perlu `@`), ditambah 88 bundled skills siap panggil.
- **Tampilan Minimalis 2-Panel (Default Kiri 30% │ Kanan 70%)**: Antarmuka bersih tanpa teks panduan shortcut yang menumpuk (seluruh tata cara pemakaian tersusun rapi di **Pengaturan → Tab 5 Panduan**). Lebar panel bisa digeser lewat drag mouse atau disembunyikan penuh lewat `/sidebar`.
- **Copy Chat Presisi Tanpa Ikut Panel Sesi**: Drag mouse langsung di ruang chat untuk otomatis menyalin teks chat saja ke clipboard, atau gunakan `/copy` (balasan terakhir) dan `/copy all` (seluruh percakapan).
- **Auto-Notifikasi Update & `/update`**: Memberi tahu otomatis ketika rilis baru tersedia di GitHub; cukup ketik `/update` (atau `prmth --update`) untuk memperbarui aplikasi.
- **Manajemen Sesi Lengkap**: Ganti, tambah (`n`), ubah nama (`r` / `/rename`), dan hapus (`d`) sesi langsung dari panel kiri atau menu sesi.
- **Multi-Provider & Form Custom API**: OpenAI, Anthropic, Google Gemini, Mistral, Ollama, plus form lengkap **Tambah Custom API** (`/add-api`) dengan **Test API** & auto-detect model.
- **Thinking Level & Visibilitas**: `low` (8k) / `medium` (32k) / `high` (64k + extended reasoning). Tampil secara default dan dapat dimatikan di **Pengaturan → Tampilan**.
- **Agentic Tools & Keamanan**: `read_file`, `write_file`, `apply_patch`, `list_files`, `run_shell` (konfirmasi `Y/N`), `git_status`, `git_diff`, `git_commit`, dan integrasi GitHub / Linear / Notion.
