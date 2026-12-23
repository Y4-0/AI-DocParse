# AI-DocParse

Fast, lean Rust web server (`axum`) that extracts structured JSON from invoices and delivery challans using **Gemini** (native PDF/image) or local **Ollama** (`qwen2.5vl:7b`), verifies **Indian GSTIN format + mod-36 checksum** and **line-item/totals arithmetic** in pure Rust, and serves a zero-build split-screen UI.

> The original Python prototype (`main.py` and `requirements.txt`) is archived under [`legacy/`](legacy/).

## Features

- **Lean `axum` server** (`src/main.rs`): static file serving, `GET /api/health`, capped multipart upload (`10 MiB`, magic-byte sniffing) on `POST /api/parse`, and live re-verification on `POST /api/verify`.
- **Typed extraction & verification** (`src/parser.rs`): `ParsedDocument` / `LineItem` structs, Gemini native PDF/image client, Ollama vision client (`localhost:11434`), pure-Rust GSTIN format + mod-36 checksum check, and line-item/subtotal/tax/grand-total checks.
- **Per-IP rate limiting** (`src/rate_limit.rs`): protects `POST /api/parse` with configurable fixed-window buckets and standard `429` + `Retry-After` responses (zero extra dependencies).
- **Fast split-screen UI** (`static/`): drag-and-drop upload, PDF/image preview, 1-click **Try Sample Invoice** (runs real Rust checks with no API key required), editable fields with debounced live badges, and 1-click **JSON / CSV** export.

## Quick Start

```sh
# 1. Run the server (defaults to http://127.0.0.1:3000)
cargo run --release

# 2. Open http://127.0.0.1:3000 and click "Try Sample Invoice"
```

### Using Gemini (native PDF & image support)

```sh
export GEMINI_API_KEY="your_key_here"
cargo run --release
```

### Using Local Ollama (PNG, JPEG, WebP)

```sh
ollama pull qwen2.5vl:7b
ollama serve
cargo run --release
```

> Ollama vision models accept images (`PNG`/`JPEG`/`WebP`), not raw PDFs. Uploading a PDF with `provider=ollama` returns a clear `400` response asking you to upload a page image or switch to Gemini.

## Configuration

Copy `.env.example` as a reference for supported environment variables:

| Variable | Default | Purpose |
| --- | --- | --- |
| `DEFAULT_PROVIDER` | `gemini` if key set, else `ollama` | Default extraction backend |
| `GEMINI_API_KEY` | unset | Enables Gemini API (`x-goog-api-key` header) |
| `GEMINI_MODEL` | `gemini-2.5-flash` | Gemini model ID |
| `OLLAMA_URL` | `http://localhost:11434` | Local or remote Ollama server URL |
| `OLLAMA_MODEL` | `qwen2.5vl:7b` | Ollama vision model name |
| `HOST` | `127.0.0.1` | Bind address |
| `PORT` | `3000` | Listen port |
| `RATE_LIMIT_MAX_REQUESTS` | `20` | Max `POST /api/parse` calls per IP per window |
| `RATE_LIMIT_WINDOW_SECS` | `60` | Rate-limit window duration in seconds |

## API Endpoints

- `GET /api/health` — server status, upload cap, rate-limit settings, and provider availability.
- `POST /api/parse` — `multipart/form-data` with `file` (PDF/PNG/JPEG/WebP, max 10 MiB) and optional `provider` (`gemini` or `ollama`). Returns `{ document, verification, elapsed_ms, ... }`.
- `POST /api/verify` — JSON `ParsedDocument` body → returns pure-Rust `VerificationReport`.

## Development & Tests

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Notes

AI extraction can still make mistakes — always review the highlighted GSTIN and arithmetic badges before exporting.
