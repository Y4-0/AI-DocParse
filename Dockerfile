# Stage 1: Build the release binary (Edition 2024 requires Rust 1.85+)
FROM rust:1-slim AS builder

WORKDIR /app

# Cache compiled dependencies in a separate layer for fast rebuilds.
# No OpenSSL dev packages needed because reqwest uses rustls-tls.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && printf 'fn main() {}\n' > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src

# Build the real server binary.
COPY src ./src
RUN touch src/main.rs && cargo build --release --locked

# Stage 2: Minimal runtime image (~80 MB total with Debian slim)
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --shell /usr/sbin/nologin appuser

WORKDIR /app

COPY --from=builder /app/target/release/ai-docparse /app/ai-docparse
COPY static ./static

RUN chown -R appuser:appuser /app

USER appuser

ENV HOST=0.0.0.0 \
    PORT=10000 \
    DEFAULT_PROVIDER=gemini \
    TRUST_PROXY=true

EXPOSE 10000

CMD ["/app/ai-docparse"]
