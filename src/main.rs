mod parser;
mod rate_limit;

use std::{net::SocketAddr, path::Path, time::Instant};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use parser::{
    DocPreset, ParseError, ParsedDocument, ParserConfig, Provider, VerificationReport,
    build_http_client, extract_document, verify_document,
};
use rate_limit::{RateLimiter, rate_limit_middleware};
use serde::Serialize;
use tower_http::{services::ServeDir, trace::TraceLayer};

const MAX_UPLOAD_BYTES: usize = 10 * 1024 * 1024;
const MULTIPART_OVERHEAD_BYTES: usize = 256 * 1024;

#[derive(Clone)]
struct AppState {
    http: reqwest::Client,
    parser: ParserConfig,
    rate_limiter: RateLimiter,
}

#[derive(Serialize)]
struct RateLimitInfo {
    max_requests: usize,
    window_secs: u64,
}

#[derive(Serialize)]
struct ProviderStatus {
    default_provider: Provider,
    gemini_configured: bool,
    gemini_model: String,
    ollama_url: String,
    ollama_model: String,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
    max_upload_bytes: usize,
    rate_limit: RateLimitInfo,
    providers: ProviderStatus,
}

#[derive(Serialize)]
struct ParseResponse {
    status: &'static str,
    provider: Provider,
    model: String,
    preset: DocPreset,
    filename: String,
    detected_format: &'static str,
    size_bytes: usize,
    elapsed_ms: u64,
    document: ParsedDocument,
    verification: VerificationReport,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

struct AppError {
    status: StatusCode,
    message: String,
}

impl AppError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl From<ParseError> for AppError {
    fn from(err: ParseError) -> Self {
        let status = match err {
            ParseError::BadInput(_) => StatusCode::BAD_REQUEST,
            ParseError::MissingApiKey(_) => StatusCode::SERVICE_UNAVAILABLE,
            ParseError::Upstream(_) | ParseError::InvalidModelJson { .. } => {
                StatusCode::BAD_GATEWAY
            }
        };
        Self::new(status, err.to_string())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorResponse {
                error: self.message,
            }),
        )
            .into_response()
    }
}

/// Parse a single `.env` line, stripping inline `#` comments for unquoted values.
fn parse_env_line(raw_line: &str) -> Option<(&str, String)> {
    let line = raw_line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (k, v) = line.split_once('=')?;
    let key = k.trim();
    if key.is_empty() {
        return None;
    }

    let raw_val = v.trim();
    let val = if let Some(quote @ ('"' | '\'')) = raw_val.chars().next() {
        if let Some(end) = raw_val[1..].find(quote) {
            raw_val[1..=end].to_string()
        } else {
            raw_val[1..].to_string()
        }
    } else {
        // Strip inline `# comment` only when `#` begins the value or follows whitespace.
        let mut cutoff = raw_val.len();
        for (idx, ch) in raw_val.char_indices() {
            if ch == '#' && (idx == 0 || raw_val[..idx].ends_with(|c: char| c.is_whitespace())) {
                cutoff = idx;
                break;
            }
        }
        raw_val[..cutoff].trim().to_string()
    };

    Some((key, val))
}

/// Zero-dependency .env loader (only sets keys not already present in the environment).
fn load_dotenv_file(path: &Path) {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return;
    };
    for raw_line in contents.lines() {
        if let Some((key, val)) = parse_env_line(raw_line)
            && std::env::var_os(key).is_none()
        {
            // SAFETY: called once on the main thread before spawning Tokio worker tasks.
            unsafe { std::env::set_var(key, val) };
        }
    }
}

fn detect_supported_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"%PDF-") {
        Some(("pdf", "application/pdf"))
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("jpeg", "image/jpeg"))
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else {
        None
    }
}

async fn security_headers(request: Request, next: Next) -> Response {
    let mut resp = next.run(request).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    resp
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        max_upload_bytes: MAX_UPLOAD_BYTES,
        rate_limit: RateLimitInfo {
            max_requests: state.rate_limiter.max_requests(),
            window_secs: state.rate_limiter.window_secs(),
        },
        providers: ProviderStatus {
            default_provider: state.parser.default_provider,
            gemini_configured: state.parser.gemini_api_key.is_some(),
            gemini_model: state.parser.gemini_model.clone(),
            ollama_url: state.parser.ollama_url.clone(),
            ollama_model: state.parser.ollama_model.clone(),
        },
    })
}

async fn verify_endpoint(Json(document): Json<ParsedDocument>) -> Json<VerificationReport> {
    Json(verify_document(&document))
}

async fn parse_document(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<ParseResponse>, AppError> {
    let mut found_file: Option<(String, Vec<u8>)> = None;
    let mut requested_provider: Option<Provider> = None;
    let mut preset = DocPreset::Auto;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|err| AppError::new(err.status(), format!("Invalid multipart upload: {err}")))?
    {
        match field.name() {
            Some("provider") => {
                let raw = field.text().await.map_err(|err| {
                    AppError::new(err.status(), format!("Invalid provider field: {err}"))
                })?;
                if !raw.trim().is_empty() {
                    requested_provider = Some(Provider::parse_name(&raw).ok_or_else(|| {
                        AppError::new(
                            StatusCode::BAD_REQUEST,
                            "Unknown provider. Expected 'gemini' or 'ollama'.",
                        )
                    })?);
                }
            }
            Some("preset") => {
                let raw = field.text().await.map_err(|err| {
                    AppError::new(err.status(), format!("Invalid preset field: {err}"))
                })?;
                preset = DocPreset::parse_name(&raw).ok_or_else(|| {
                    AppError::new(
                        StatusCode::BAD_REQUEST,
                        "Unknown preset. Expected auto, gst_invoice, delivery_challan, or receipt.",
                    )
                })?;
            }
            Some("file") => {
                let filename = field
                    .file_name()
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| "upload".to_string());

                let mut bytes = Vec::new();
                while let Some(chunk) = field.chunk().await.map_err(|err| {
                    AppError::new(err.status(), format!("Failed reading upload: {err}"))
                })? {
                    if bytes.len() + chunk.len() > MAX_UPLOAD_BYTES {
                        return Err(AppError::new(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            format!(
                                "File exceeds the {} MB limit.",
                                MAX_UPLOAD_BYTES / (1024 * 1024)
                            ),
                        ));
                    }
                    bytes.extend_from_slice(&chunk);
                }
                found_file = Some((filename, bytes));
            }
            _ => continue,
        }
    }

    let (filename, bytes) = found_file
        .ok_or_else(|| AppError::new(StatusCode::BAD_REQUEST, "Missing multipart field 'file'."))?;

    if bytes.is_empty() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "Uploaded file is empty.",
        ));
    }

    let (detected_format, mime_type) = detect_supported_format(&bytes).ok_or_else(|| {
        AppError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Unsupported file type. Upload a PDF, PNG, JPEG, or WebP file.",
        )
    })?;

    let size_bytes = bytes.len();
    let provider = requested_provider.unwrap_or(state.parser.default_provider);
    let started = Instant::now();
    // Move `bytes` into extract_document so the raw buffer can be dropped right after base64 encoding.
    let output = extract_document(
        &state.http,
        &state.parser,
        provider,
        preset,
        bytes,
        mime_type,
    )
    .await?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let verification = verify_document(&output.document);

    tracing::info!(
        filename = %filename,
        detected_format,
        size_bytes,
        provider = ?output.provider,
        preset = ?preset,
        model = %output.model,
        elapsed_ms,
        overall_status = ?verification.overall_status,
        "Parsed document"
    );

    Ok(Json(ParseResponse {
        status: "parsed",
        provider: output.provider,
        model: output.model,
        preset,
        filename,
        detected_format,
        size_bytes,
        elapsed_ms,
        document: output.document,
        verification,
    }))
}

fn build_app(state: AppState) -> Router {
    let parse_route = Router::new()
        .route("/parse", post(parse_document))
        .route_layer(middleware::from_fn_with_state(
            state.rate_limiter.clone(),
            rate_limit_middleware,
        ))
        .layer(DefaultBodyLimit::max(
            MAX_UPLOAD_BYTES + MULTIPART_OVERHEAD_BYTES,
        ));

    let api = Router::new()
        .route("/health", get(health))
        .route("/verify", post(verify_endpoint))
        .merge(parse_route);

    Router::new()
        .nest("/api", api)
        .fallback_service(ServeDir::new("static"))
        .with_state(state)
        .layer(middleware::from_fn(security_headers))
        .layer(TraceLayer::new_for_http())
}

fn main() {
    load_dotenv_file(Path::new(".env"));

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build Tokio runtime")
        .block_on(run_server());
}

async fn run_server() {
    tracing_subscriber::fmt::init();

    let state = AppState {
        http: build_http_client(),
        parser: ParserConfig::from_env(),
        rate_limiter: RateLimiter::from_env(),
    };

    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .expect("HOST and PORT must form a valid socket address");

    tracing::info!(
        default_provider = ?state.parser.default_provider,
        gemini_configured = state.parser.gemini_api_key.is_some(),
        ollama_url = %state.parser.ollama_url,
        "AI-DocParse listening on http://{addr}"
    );

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind TCP listener");

    axum::serve(
        listener,
        build_app(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .expect("server error");
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Shutdown signal received, stopping server");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn test_state() -> AppState {
        AppState {
            http: build_http_client(),
            parser: ParserConfig {
                gemini_api_key: None,
                gemini_model: "gemini-3.5-flash-lite".to_string(),
                ollama_url: "http://localhost:11434".to_string(),
                ollama_model: "qwen2.5vl:7b".to_string(),
                default_provider: Provider::Ollama,
            },
            rate_limiter: RateLimiter::new(50, std::time::Duration::from_secs(60)),
        }
    }

    fn multipart_file(boundary: &str, field_name: &str, filename: &str, bytes: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{field_name}\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        body
    }

    fn multipart_with_provider(
        boundary: &str,
        provider: &str,
        filename: &str,
        bytes: &[u8],
    ) -> Vec<u8> {
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"provider\"\r\n\r\n{provider}\r\n"
        )
        .into_bytes();
        body.extend_from_slice(&multipart_file(boundary, "file", filename, bytes));
        body
    }

    fn post_multipart(boundary: &str, body: Vec<u8>) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/api/parse")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap()
    }

    #[test]
    fn parses_dotenv_lines_with_inline_comments_and_quotes() {
        assert_eq!(
            parse_env_line("PORT=3000 # local dev"),
            Some(("PORT", "3000".to_string()))
        );
        assert_eq!(
            parse_env_line("KEY=\"abc#123\" # trailing"),
            Some(("KEY", "abc#123".to_string()))
        );
        assert_eq!(
            parse_env_line("URL='http://localhost:11434'"),
            Some(("URL", "http://localhost:11434".to_string()))
        );
        assert_eq!(
            parse_env_line("TOKEN=foo#bar"),
            Some(("TOKEN", "foo#bar".to_string()))
        );
        assert_eq!(
            parse_env_line("EMPTY= # comment"),
            Some(("EMPTY", String::new()))
        );
        assert_eq!(parse_env_line("# full comment"), None);
    }

    #[test]
    fn detects_supported_magic_bytes() {
        assert_eq!(
            detect_supported_format(b"%PDF-1.7\n"),
            Some(("pdf", "application/pdf"))
        );
        assert_eq!(
            detect_supported_format(b"\x89PNG\r\n\x1a\nrest"),
            Some(("png", "image/png"))
        );
        assert_eq!(
            detect_supported_format(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(("jpeg", "image/jpeg"))
        );
        assert_eq!(
            detect_supported_format(b"RIFF\x00\x00\x00\x00WEBP"),
            Some(("webp", "image/webp"))
        );
        assert_eq!(detect_supported_format(b"hello world"), None);
    }

    #[tokio::test]
    async fn health_and_static_ui_work_with_security_headers() {
        let app = build_app(test_state());

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["status"], "ok");

        let ui = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(ui.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn verify_endpoint_runs_pure_rust_checks() {
        let payload = serde_json::json!({
            "subtotal": 100.0,
            "tax_total": 18.0,
            "grand_total": 118.0,
            "line_items": [
                { "description": "Consulting", "quantity": 2.0, "unit_price": 50.0, "tax_rate": 18.0, "line_total": 100.0 }
            ]
        });
        let resp = build_app(test_state())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json: serde_json::Value =
            serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(json["overall_status"], "pass");
    }

    #[tokio::test]
    async fn parse_validates_uploads_and_provider_rules() {
        let b = "TESTBOUNDARY";
        let cases = vec![
            (
                multipart_file(b, "doc", "a.pdf", b"%PDF-1.4\n"),
                StatusCode::BAD_REQUEST,
            ),
            (
                multipart_file(b, "file", "empty.pdf", b""),
                StatusCode::BAD_REQUEST,
            ),
            (
                multipart_file(b, "file", "notes.txt", b"plain text"),
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ),
            (
                multipart_with_provider(b, "unknown", "a.pdf", b"%PDF-1.4\n"),
                StatusCode::BAD_REQUEST,
            ),
            (
                multipart_with_provider(b, "ollama", "a.pdf", b"%PDF-1.4\n"),
                StatusCode::BAD_REQUEST,
            ),
            (
                multipart_with_provider(b, "gemini", "a.pdf", b"%PDF-1.4\n"),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ];
        for (body, expected) in cases {
            let resp = build_app(test_state())
                .oneshot(post_multipart(b, body))
                .await
                .unwrap();
            assert_eq!(resp.status(), expected);
        }

        let mut big_pdf = b"%PDF-1.4\n".to_vec();
        big_pdf.resize(MAX_UPLOAD_BYTES + 1, b'0');
        let resp = build_app(test_state())
            .oneshot(post_multipart(
                b,
                multipart_file(b, "file", "huge.pdf", &big_pdf),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn parse_route_rate_limits_per_ip_with_retry_after() {
        let mut state = test_state();
        state.rate_limiter = RateLimiter::new(2, std::time::Duration::from_secs(60));
        let app = build_app(state);

        let make_req = |octet: u8| {
            let mut req = post_multipart("RL", multipart_file("RL", "file", "empty.pdf", b""));
            req.extensions_mut()
                .insert(ConnectInfo(SocketAddr::from(([10, 0, 0, octet], 4000))));
            req
        };

        assert_eq!(
            app.clone().oneshot(make_req(1)).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            app.clone().oneshot(make_req(1)).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );

        let limited = app.clone().oneshot(make_req(1)).await.unwrap();
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(limited.headers().contains_key(header::RETRY_AFTER));

        assert_eq!(
            app.clone().oneshot(make_req(2)).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
}
