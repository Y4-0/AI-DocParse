<div align="center">

# ⚡ AI-DocParse

**Fast, lean Rust web app that extracts structured JSON from invoices and delivery challans using Google Gemini or local Ollama vision models — with pure-Rust Indian GSTIN checksum & arithmetic verification.**

### 🚀 [Open Live Preview →](https://ai-docparse.onrender.com/)

`Rust (Edition 2024)` · `Axum 0.8` · `Tokio` · `Reqwest (rustls)` · `Google Gemini` · `Ollama Vision` · `Zero-Build Vanilla UI`

</div>

> **Try it in 5 seconds:** Open the [Live Preview](https://ai-docparse.onrender.com/) and click **Try Sample Invoice** to test live pure-Rust GSTIN mod-36 checksum & totals verification — no account and no API key required.

---

## ✨ What It Does

AI-DocParse pairs a lightweight single-binary Rust (`axum`) backend with a zero-framework split-screen web UI so you can upload PDFs or images, inspect extracted line items side by side with the original document, verify Indian GSTINs and math in real time, and export clean **JSON** or **CSV**.

| Capability | Highlights |
| --- | --- |
| **Dual Extraction Engines** | **Google Gemini** (`gemini-3.5-flash-lite`) supports native PDFs and images with strict `responseSchema` JSON output; **Local Ollama** runs vision models (`qwen3.5:9b`, `gemma4:12b`, `qwen2.5vl:7b`) privately on your machine for PNG, JPEG, and WebP images. |
| **Pure-Rust Verification** | Validates 15-character **Indian GSTIN** format, state codes (including historical `25`/`28` codes), and mod-36 checksums, plus cross-checks every line item, subtotal, tax total, and grand total on every edit. |
| **Split-Screen Review UI** | Drag-and-drop upload, scrollable zoomable image preview & inline PDF viewer, editable invoice/challan form, raw JSON view, 1-click **Recalc**, Dark/Light theme, and 1-click **JSON / CSV** export. |
| **Fast & Lightweight** | Client-side 2000px image downscaling before upload, zero JS build step or frontend frameworks, and immediate buffer cleanup in Rust to keep peak memory low. |
| **Hardened by Default** | 10 MiB upload cap with magic-byte sniffing, `x-goog-api-key` header auth, model-name path validation, and dependency-free per-IP fixed-window rate limiting (`429` + `Retry-After`). |

---

## 🏗️ Architecture

```text
AI-DocParse/
├── src/
│   ├── main.rs        # Axum HTTP server, static file serving, /api/health, /api/parse, /api/verify, .env loader
│   ├── parser.rs      # Typed ParsedDocument/LineItem structs, Gemini & Ollama clients, GSTIN & math verifier
│   └── rate_limit.rs  # Lock-light per-IP fixed-window rate limiter with standard Retry-After headers
├── static/
│   ├── index.html     # Zero-build split-screen workspace
│   ├── style.css      # Responsive dark/light theme & scrollable preview styling
│   └── app.js         # Upload, client-side downscaling, live debounced verification, JSON/CSV export
├── legacy/            # Archived original Python prototype (main.py, requirements.txt)
├── .env.example       # Environment variable reference
└── Cargo.toml         # Rust crate manifest
```

---

## 🔌 API Endpoints

| Endpoint | Method | Description |
| --- | --- | --- |
| `/api/health` | `GET` | Returns server status, upload cap, rate-limit config, and configured provider availability. |
| `/api/parse` | `POST` | Accepts `multipart/form-data` (`file`: PDF/PNG/JPEG/WebP up to 10 MiB, optional `provider` & `doc_type`). Returns `{ document, verification, elapsed_ms, ... }`. |
| `/api/verify` | `POST` | Accepts a JSON `ParsedDocument` body and returns a pure-Rust `VerificationReport`. |

---

## ⚙️ Configuration

Copy `.env.example` to `.env` and adjust as needed:

| Variable | Default | Purpose |
| --- | --- | --- |
| `DEFAULT_PROVIDER` | `gemini` if key set, else `ollama` | Default extraction backend (`gemini` or `ollama`) |
| `GEMINI_API_KEY` | *(unset)* | Enables Google Gemini API via `x-goog-api-key` header |
| `GEMINI_MODEL` | `gemini-3.5-flash-lite` | Gemini model ID |
| `OLLAMA_URL` | `http://localhost:11434` | Local or remote Ollama server URL |
| `OLLAMA_MODEL` | `qwen2.5vl:7b` | Local Ollama vision model (e.g., `qwen3.5:9b`, `gemma4:12b`, `qwen2.5vl:7b`) |
| `HOST` | `127.0.0.1` | Server bind address |
| `PORT` | `3000` | Server listen port |
| `RATE_LIMIT_MAX_REQUESTS` | `20` | Max `POST /api/parse` requests per IP per window |
| `RATE_LIMIT_WINDOW_SECS` | `60` | Rate-limit window duration in seconds |

---

## 💻 Quick Start

```bash
# 1. Copy environment template and fill in your key or Ollama model
cp .env.example .env

# 2. Run the server (defaults to http://127.0.0.1:3000)
cargo run --release
```

Open `http://127.0.0.1:3000` in your browser, drop an invoice/challan, or click **Try Sample Invoice**.

### Using Google Gemini (Native PDF & Images)

```bash
export GEMINI_API_KEY="your_gemini_api_key_here"
cargo run --release
```

### Using Local Ollama (PNG, JPEG, WebP)

```bash
ollama pull qwen3.5:9b   # or gemma4:12b / qwen2.5vl:7b
ollama serve
OLLAMA_MODEL=qwen3.5:9b cargo run --release
```

> **Note:** Ollama vision models accept images (`PNG`, `JPEG`, `WebP`), not raw PDFs. Uploading a PDF with `provider=ollama` returns a clear `400` response prompting you to upload a page image or switch to Gemini.

---

## 🧪 Development & Tests

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

---

## 🌐 Live Preview & Free Cloud Deployment (Render)

- **Preview URL:** [ai-docparse.onrender.com](https://ai-docparse.onrender.com/)

AI-DocParse ships with a portable multi-stage [`Dockerfile`](Dockerfile), [`.dockerignore`](.dockerignore), and [`render.yaml`](render.yaml) ready for **Render's Free Web Service tier** (512 MB RAM, 750 free hours/month, auto HTTPS — free instances spin down after 15 min idle and wake on the next request).

1. Push this repo to GitHub.
2. In Render, click **New → Blueprint** and select this repository (it detects `render.yaml` automatically).
3. When prompted for `GEMINI_API_KEY`, paste your Gemini API key (or leave it unset if you only want **Demo Data (No AI)**).
4. Once live, copy your `https://<app>.onrender.com` URL into the preview links above.

> **Ollama on cloud hosting:** Local Ollama (`http://localhost:11434`) is **local-only** and is not expected to run on the free cloud preview. Use **Gemini** or **Demo Data (No AI)** on the hosted preview, and keep Ollama for local runs.
>
> **Other free Docker hosts:** The same `Dockerfile` works out of the box on Koyeb's free tier, Railway, Fly.io, or Google Cloud Run — just bind `HOST=0.0.0.0` and match the host's `PORT` env var.

> AI extraction can still make mistakes — always review the highlighted GSTIN and arithmetic verification badges before exporting.
