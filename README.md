<p align="center">
  <img src="assets/logo.png" alt="Primatha CLI Logo" width="160" />
</p>

<h1 align="center">Primatha (<code>prmth</code>)</h1>

<p align="center">
  Minimalist, dark-theme agentic coding &amp; design CLI built in Rust (<code>ratatui</code> + <code>crossterm</code>).
</p>

---

## Tampilan UI & Fitur Utama

### 1. Layar Utama — Layout 2 Panel (Default 30% │ 70%)
<p align="center">
  <img src="assets/screenshots/tui-main.png" alt="Primatha Main TUI Layout" width="900" />
</p>

- **Panel Kiri (30% default — Sesi & Info):** Menampilkan nama sesi aktif, pemakaian token terhadap context window `200k` lengkap dengan progress bar, tanggal **Dibuat** & **Diperbarui**, serta daftar riwayat sesi. Lebar panel bisa digeser langsung lewat drag mouse pada garis pembatas (`Alt+[` / `Alt+]`) atau disembunyikan penuh dengan `/sidebar` (`Alt-B`).
- **Panel Kanan (70% default — Ruang Chat):**
  - **Background Chat Terpisah (Full-Width):** Pesan **You** tampil dengan bubble bernuansa ungu gelap (`#382F42`), sedangkan balasan **◆ Primatha** tampil dengan bubble charcoal (`#212126`) serta blok kode (`#18181C`).
  - **AI Thinking Transparan:** Proses berpikir AI (`▾ Thinking`) tampil secara default di atas balasan agar alur nalar terlihat jelas, dan bisa dimatikan kapan saja di **Pengaturan → Tampilan** atau lewat `Ctrl-O`.
  - **Tool Action Badges:** Setiap aksi agen ditandai badge berwarna `[FILE]`, `[PATCH]`, `[SHELL]` (dengan konfirmasi `Y/N`), `[GIT]`, dan `[API]`.
  - **Copy Chat Presisi:** Drag teks langsung di area chat (otomatis menyalin teks chat saja tanpa panel kiri) atau gunakan `/copy` dan `/copy all`.

---

### 2. Command Palette (`Ctrl-P`)
<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Ctrl-P Command Palette" width="900" />
</p>

Menu pencarian cepat (*fuzzy search*) untuk mengakses seluruh fitur dalam satu tempat:
- `Switch Model` (`/model`) — pilih provider, model, dan level thinking (`low` 8k / `medium` 32k / `high` 64k).
- `Add Custom API` (`/add-api`) — tambahkan endpoint OpenAI-compatible baru.
- `Switch Session`, `New Session`, `Rename Session` — kelola sesi percakapan.
- `Copy Last AI Response` / `Copy Entire Chat` (`/copy`, `/copy all`).
- `Toggle Session Sidebar` (`/sidebar`), `Git` (`/git`), `Add Skill` (`/add-skill`), `Update Primatha` (`/update`).

---

### 3. Form Lengkap Tambah Custom API (`/add-api`)
<p align="center">
  <img src="assets/screenshots/custom-api.png" alt="Form Tambah Custom API" width="900" />
</p>

Mendukung **OpenAI**, **Anthropic**, **Google Gemini**, **Mistral**, **Ollama (local)**, serta endpoint **OpenAI-compatible** apa pun (OpenRouter, Groq, DeepSeek, vLLM, dll.):
- Seluruh input tampil sekaligus dalam 1 form: **1. Nama**, **2. URL**, **3. API Key** (masked), **4. Model**, dan opsi **Aktifkan Now**.
- Tombol **`[ Test API ]`** (`Ctrl-T`) langsung menguji koneksi & autentikasi endpoint sekaligus mendeteksi daftar model yang tersedia sebelum disimpan ke `~/.primatha/config.toml` (`[ Konfirmasi & Simpan ]` / `Ctrl-S`).

---

### 4. Pengaturan & Menu Panduan (`/settings` · `/guide`)
<p align="center">
  <img src="assets/screenshots/settings-guide.png" alt="Pengaturan dan Tab Panduan" width="900" />
</p>

Antarmuka utama dibuat bersih tanpa tumpukan teks shortcut—seluruh pengaturan dan dokumentasi pemakaian dirapikan dalam **5 tab Pengaturan**:
1. **API Keys:** Kelola API key & base URL setiap provider (atau tekan `a` untuk tambah Custom API).
2. **Memory (Supermemory):** Memori persisten bawaan (`~/.primatha/memory.json`) yang aktif otomatis di setiap percakapan; bisa dicari, ditambah, diedit, atau dihapus.
3. **Integrations:** Hubungkan **GitHub**, **Linear**, dan **Notion** via API token atau OAuth2 browser callback.
4. **Tampilan:** Ubah tema (`Dark` / `Light`), nyalakan/matikan **Tampilkan AI Thinking**, toggle **Panel Sesi Kiri**, konfirmasi shell, dan interaksi mouse lengkap dengan pratinjau langsung.
5. **Panduan:** Daftar lengkap tata cara pemakaian, navigasi, manajemen sesi, copy chat, dan pembaruan sistem.

---

### 5. Karakter & Skill Bawaan + Auto-Update (`/update`)
- **Built-in Engineering & Design Brain:** Intisari `ui-ux-pro-max`, `design-system` (3-layer design tokens), `ui-styling`, disiplin kode OpenCode, serta `mattpocock/skills` tertanam otomatis di sistem—mencegah hasil UI terlihat seperti template AI generik, plus dukungan auto-load `AGENTS.md` / `CLAUDE.md` proyek.
- **88 Bundled Skills Siap Pakai:** Panggil skill spesifik lewat `@nama_skill` + `Tab` (termasuk `@primatha`, `@codebase-design`, `@tdd`, `@diagnosing-bugs`, `@grill-me`, `@gsap-*`, dll.).
- **Auto-Notifikasi Update & `/update`:** `prmth` otomatis mengecek rilis terbaru di GitHub dan menampilkan notifikasi jika ada pembaruan—cukup ketik `/update` (atau `prmth --update`) untuk memperbarui.

---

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

Setelah terinstall, jalankan dari terminal mana saja:
```bash
prmth
# atau
primatha
```
