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

- **Layout 2-Panel Resizable (Default Kiri 30% │ Kanan 70%)**: Panel kiri menampilkan info sesi (nama, token context `200k`, tanggal dibuat, terakhir diperbarui) & daftar sesi; panel kanan menampilkan chat dengan bubble full-width berbeda antara User & AI. Bisa di-resize langsung lewat drag mouse atau `Alt+[` / `Alt+]`.
- **Manajemen Sesi Lengkap**: Ganti, tambah (`n`), ubah nama (`r` / `/rename`), dan hapus (`d`) sesi dari panel kiri (`Ctrl-B`) atau `Ctrl-P → Switch Session`.
- **Ctrl-P Command Palette**: Pencarian fuzzy untuk `Switch Model`, `Add Custom API`, `Switch Session`, `Open Settings`, `Connect Integration`, `Hide/Show Thinking`, `Add Skill`, `Skills`, `Git`, dan `Clear Context`.
- **Multi-Provider & Form Custom API**: OpenAI, Anthropic, Google Gemini, Mistral, Ollama, plus form penuh **Tambah Custom API** (`/add-api`) untuk endpoint OpenAI-compatible lengkap dengan **Test API** & deteksi model otomatis.
- **Thinking Level & Visibilitas**: `low` (8k) / `medium` (32k) / `high` (64k + extended reasoning). Tampil secara default, bisa dimatikan di **Settings → Theme → Tampilkan AI Thinking**.
- **Agentic Tools & Keamanan**: `read_file`, `write_file`, `apply_patch`, `list_files`, `run_shell` (konfirmasi `Y/N`), `git_status`, `git_diff`, `git_commit`, dan integrasi GitHub / Linear / Notion.
- **Skill System & Builtin Supermemory**: Bundled 57 skill siap pakai via `@nama_skill` (termasuk `@primatha`, `@ui-ux-pro-max`, `@gsap-*`, `@design-system`, `@slides`, dll.) + memori persisten bawaan di `~/.primatha/memory.json`.
