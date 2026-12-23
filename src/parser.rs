use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

const GSTIN_ALPHABET: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const MATH_TOLERANCE: f64 = 0.05;

const SYSTEM_PROMPT: &str = r#"You are an expert invoice, delivery challan, and receipt parser.
Extract structured data from the attached document and respond with valid JSON ONLY.
Do not wrap the response in markdown fences or add commentary.
Use null for missing fields and plain numbers (not currency-formatted strings) for numeric fields.
Follow this exact JSON schema:
{
  "document_type": string | null,
  "document_number": string | null,
  "document_date": string | null,
  "seller_name": string | null,
  "seller_gstin": string | null,
  "buyer_name": string | null,
  "buyer_gstin": string | null,
  "place_of_supply": string | null,
  "currency": string | null,
  "subtotal": number | null,
  "tax_total": number | null,
  "grand_total": number | null,
  "line_items": [
    {
      "description": string,
      "hsn_sac": string | null,
      "model": string | null,
      "make": string | null,
      "quantity": number | null,
      "unit": string | null,
      "unit_price": number | null,
      "tax_rate": number | null,
      "line_total": number | null
    }
  ],
  "notes": string | null
}"#;

/// Extract the first real numeric token from a string (e.g. "Rs. 500" -> 500.0,
/// "INR 1,770.50" -> 1770.5, "No. 2" -> 2.0, "10-12" -> 10.0).
fn extract_first_number(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let has_minus = bytes[i] == b'-';
        if has_minus {
            i += 1;
            if i >= bytes.len() {
                return None;
            }
        }

        // Only treat a token as a number if it begins with a digit, or '.' followed by a digit.
        let starts_num = bytes[i].is_ascii_digit()
            || (bytes[i] == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit());
        if !starts_num {
            if !has_minus {
                i += 1;
            }
            continue;
        }

        let mut token = String::new();
        if has_minus {
            token.push('-');
        }

        let mut seen_dot = false;
        let mut seen_digit = false;
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_digit() {
                token.push(b as char);
                seen_digit = true;
                i += 1;
            } else if b == b',' && seen_digit && !seen_dot {
                // Allow thousand separators only when followed by another digit.
                if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                    i += 1;
                } else {
                    break;
                }
            } else if b == b'.' && !seen_dot && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit()
            {
                seen_dot = true;
                token.push('.');
                i += 1;
            } else {
                break;
            }
        }

        if seen_digit {
            return token.parse::<f64>().ok().filter(|f| f.is_finite());
        }
    }
    None
}

/// Tolerant numeric deserializer: accepts JSON numbers AND strings like "Rs. 500" or "₹1,200.50".
fn deserialize_opt_f64<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<Value>::deserialize(deserializer)?;
    Ok(match val {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()),
        Some(Value::String(s)) => extract_first_number(&s),
        _ => None,
    })
}

fn is_safe_model_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn gemini_response_schema() -> Value {
    let nullable_str = json!({ "type": "STRING", "nullable": true });
    let nullable_num = json!({ "type": "NUMBER", "nullable": true });
    json!({
        "type": "OBJECT",
        "properties": {
            "document_type": nullable_str,
            "document_number": nullable_str,
            "document_date": nullable_str,
            "seller_name": nullable_str,
            "seller_gstin": nullable_str,
            "buyer_name": nullable_str,
            "buyer_gstin": nullable_str,
            "place_of_supply": nullable_str,
            "currency": nullable_str,
            "subtotal": nullable_num,
            "tax_total": nullable_num,
            "grand_total": nullable_num,
            "line_items": {
                "type": "ARRAY",
                "items": {
                    "type": "OBJECT",
                    "properties": {
                        "description": { "type": "STRING" },
                        "hsn_sac": nullable_str,
                        "model": nullable_str,
                        "make": nullable_str,
                        "quantity": nullable_num,
                        "unit": nullable_str,
                        "unit_price": nullable_num,
                        "tax_rate": nullable_num,
                        "line_total": nullable_num
                    },
                    "required": ["description"]
                }
            },
            "notes": nullable_str
        },
        "required": ["line_items"]
    })
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Gemini,
    Ollama,
}

impl Provider {
    pub fn parse_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "gemini" => Some(Self::Gemini),
            "ollama" => Some(Self::Ollama),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum DocPreset {
    #[default]
    Auto,
    GstInvoice,
    DeliveryChallan,
    Receipt,
}

impl DocPreset {
    pub fn parse_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Some(Self::Auto),
            "gst_invoice" | "invoice" => Some(Self::GstInvoice),
            "delivery_challan" | "challan" => Some(Self::DeliveryChallan),
            "receipt" => Some(Self::Receipt),
            _ => None,
        }
    }

    fn user_instruction(self) -> &'static str {
        match self {
            Self::Auto => "Extract all invoice, delivery challan, or receipt fields as JSON.",
            Self::GstInvoice => {
                "This is a GST Tax Invoice. Carefully extract seller/buyer GSTINs, HSN/SAC codes, tax rates, subtotal, CGST/SGST/IGST sum as tax_total, and grand_total."
            }
            Self::DeliveryChallan => {
                "This is a Delivery Challan. Prioritize document_number, dates, seller/buyer details, item descriptions, model/make, units, and quantities."
            }
            Self::Receipt => {
                "This is a Payment Receipt. Prioritize vendor name, receipt number, date, line items, taxes, and grand_total."
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParserConfig {
    pub gemini_api_key: Option<String>,
    pub gemini_model: String,
    pub ollama_url: String,
    pub ollama_model: String,
    pub default_provider: Provider,
}

impl ParserConfig {
    pub fn from_env() -> Self {
        let gemini_api_key = std::env::var("GEMINI_API_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty() && k != "your_gemini_api_key_here");

        let gemini_model = std::env::var("GEMINI_MODEL")
            .ok()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| "gemini-3.5-flash-lite".to_string());

        let ollama_url = std::env::var("OLLAMA_URL")
            .ok()
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| "http://localhost:11434".to_string())
            .trim_end_matches('/')
            .to_string();

        let ollama_model = std::env::var("OLLAMA_MODEL")
            .ok()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| "qwen2.5vl:7b".to_string());

        let default_provider = std::env::var("DEFAULT_PROVIDER")
            .ok()
            .and_then(|p| Provider::parse_name(&p))
            .unwrap_or(if gemini_api_key.is_some() {
                Provider::Gemini
            } else {
                Provider::Ollama
            });

        Self {
            gemini_api_key,
            gemini_model,
            ollama_url,
            ollama_model,
            default_provider,
        }
    }
}

pub fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .expect("failed to build HTTP client")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LineItem {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub hsn_sac: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub make: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub quantity: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub unit_price: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub tax_rate: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub line_total: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ParsedDocument {
    #[serde(default)]
    pub document_type: Option<String>,
    #[serde(default)]
    pub document_number: Option<String>,
    #[serde(default)]
    pub document_date: Option<String>,
    #[serde(default)]
    pub seller_name: Option<String>,
    #[serde(default)]
    pub seller_gstin: Option<String>,
    #[serde(default)]
    pub buyer_name: Option<String>,
    #[serde(default)]
    pub buyer_gstin: Option<String>,
    #[serde(default)]
    pub place_of_supply: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub subtotal: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub tax_total: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub grand_total: Option<f64>,
    #[serde(default)]
    pub line_items: Vec<LineItem>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GstinCheck {
    pub value: Option<String>,
    pub format_valid: Option<bool>,
    pub checksum_valid: Option<bool>,
    pub state_code: Option<String>,
    pub state_name: Option<String>,
    pub status: CheckStatus,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LineItemCheck {
    pub index: usize,
    pub expected_total: Option<f64>,
    pub reported_total: Option<f64>,
    pub diff: Option<f64>,
    pub status: CheckStatus,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TotalsCheck {
    pub sum_of_lines: Option<f64>,
    pub reported_subtotal: Option<f64>,
    pub expected_tax_total: Option<f64>,
    pub reported_tax_total: Option<f64>,
    pub expected_grand_total: Option<f64>,
    pub reported_grand_total: Option<f64>,
    pub status: CheckStatus,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerificationReport {
    pub seller_gstin: GstinCheck,
    pub buyer_gstin: GstinCheck,
    pub line_items: Vec<LineItemCheck>,
    pub totals: TotalsCheck,
    pub overall_status: CheckStatus,
}

#[derive(Debug)]
pub enum ParseError {
    BadInput(String),
    MissingApiKey(String),
    Upstream(String),
    InvalidModelJson { message: String, raw: String },
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadInput(msg) | Self::MissingApiKey(msg) | Self::Upstream(msg) => {
                write!(f, "{msg}")
            }
            Self::InvalidModelJson { message, raw } => {
                let preview: String = raw.chars().take(240).collect();
                write!(f, "{message} (raw preview: {preview})")
            }
        }
    }
}

pub struct ExtractionOutput {
    pub provider: Provider,
    pub model: String,
    pub document: ParsedDocument,
}

pub async fn extract_document(
    client: &reqwest::Client,
    config: &ParserConfig,
    provider: Provider,
    preset: DocPreset,
    bytes: Vec<u8>,
    mime_type: &str,
) -> Result<ExtractionOutput, ParseError> {
    let (model, raw_text) = match provider {
        Provider::Gemini => (
            config.gemini_model.clone(),
            call_gemini(client, config, preset, bytes, mime_type).await?,
        ),
        Provider::Ollama => {
            if mime_type == "application/pdf" {
                return Err(ParseError::BadInput(
                    "Ollama vision models accept images (PNG/JPEG/WebP), not raw PDFs. Upload a page image or switch provider to Gemini.".to_string(),
                ));
            }
            (
                config.ollama_model.clone(),
                call_ollama(client, config, preset, bytes).await?,
            )
        }
    };

    let document = parse_model_json(&raw_text)?;
    Ok(ExtractionOutput {
        provider,
        model,
        document,
    })
}

async fn call_gemini(
    client: &reqwest::Client,
    config: &ParserConfig,
    preset: DocPreset,
    bytes: Vec<u8>,
    mime_type: &str,
) -> Result<String, ParseError> {
    let api_key = config.gemini_api_key.as_deref().ok_or_else(|| {
        ParseError::MissingApiKey(
            "GEMINI_API_KEY is not set. Add it to .env or switch provider to Ollama.".to_string(),
        )
    })?;

    if !is_safe_model_name(&config.gemini_model) {
        return Err(ParseError::BadInput(format!(
            "Invalid GEMINI_MODEL '{}'. Only letters, digits, '.', '_', and '-' are allowed.",
            config.gemini_model
        )));
    }

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        config.gemini_model
    );

    let encoded = BASE64.encode(&bytes);
    drop(bytes);

    let payload = json!({
        "system_instruction": { "parts": [{ "text": SYSTEM_PROMPT }] },
        "contents": [{
            "role": "user",
            "parts": [
                { "text": preset.user_instruction() },
                { "inline_data": { "mime_type": mime_type, "data": encoded } }
            ]
        }],
        "generationConfig": {
            "temperature": 0.0,
            "responseMimeType": "application/json",
            "responseSchema": gemini_response_schema()
        }
    });
    drop(encoded);

    let response = client
        .post(&url)
        .header("x-goog-api-key", api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|err| ParseError::Upstream(format!("Gemini request failed: {err}")))?;

    let status = response.status();
    let body_text = response
        .text()
        .await
        .map_err(|err| ParseError::Upstream(format!("Failed reading Gemini response: {err}")))?;

    if !status.is_success() {
        return Err(ParseError::Upstream(format!(
            "Gemini returned HTTP {status}: {}",
            truncate_preview(&body_text, 300)
        )));
    }

    let body: Value = serde_json::from_str(&body_text)
        .map_err(|err| ParseError::Upstream(format!("Gemini response was not JSON: {err}")))?;

    body["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            ParseError::Upstream("Gemini response did not contain candidate text.".to_string())
        })
}

async fn call_ollama(
    client: &reqwest::Client,
    config: &ParserConfig,
    preset: DocPreset,
    bytes: Vec<u8>,
) -> Result<String, ParseError> {
    let url = format!("{}/api/chat", config.ollama_url);
    let encoded = BASE64.encode(&bytes);
    drop(bytes);

    let payload = json!({
        "model": config.ollama_model,
        "stream": false,
        "format": "json",
        "options": { "temperature": 0.0 },
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": preset.user_instruction(), "images": [encoded] }
        ]
    });
    drop(encoded);

    let response = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|err| {
            ParseError::Upstream(format!(
                "Could not reach Ollama at {} ({err}). Is `ollama serve` running?",
                config.ollama_url
            ))
        })?;

    let status = response.status();
    let body_text = response
        .text()
        .await
        .map_err(|err| ParseError::Upstream(format!("Failed reading Ollama response: {err}")))?;

    if !status.is_success() {
        return Err(ParseError::Upstream(format!(
            "Ollama returned HTTP {status}: {}",
            truncate_preview(&body_text, 300)
        )));
    }

    let body: Value = serde_json::from_str(&body_text)
        .map_err(|err| ParseError::Upstream(format!("Ollama response was not JSON: {err}")))?;

    body["message"]["content"]
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            ParseError::Upstream("Ollama response did not contain message.content.".to_string())
        })
}

fn extract_json_slice(raw: &str) -> &str {
    let trimmed = raw.trim();
    let without_fences = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(str::trim_start)
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);

    match (without_fences.find('{'), without_fences.rfind('}')) {
        (Some(start), Some(end)) if start <= end => &without_fences[start..=end],
        _ => without_fences,
    }
}

pub fn parse_model_json(raw: &str) -> Result<ParsedDocument, ParseError> {
    let slice = extract_json_slice(raw);
    serde_json::from_str::<ParsedDocument>(slice).map_err(|err| ParseError::InvalidModelJson {
        message: format!("Model returned invalid document JSON: {err}"),
        raw: raw.to_string(),
    })
}

pub fn gstin_state_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "01" => "Jammu & Kashmir",
        "02" => "Himachal Pradesh",
        "03" => "Punjab",
        "04" => "Chandigarh",
        "05" => "Uttarakhand",
        "06" => "Haryana",
        "07" => "Delhi",
        "08" => "Rajasthan",
        "09" => "Uttar Pradesh",
        "10" => "Bihar",
        "11" => "Sikkim",
        "12" => "Arunachal Pradesh",
        "13" => "Nagaland",
        "14" => "Manipur",
        "15" => "Mizoram",
        "16" => "Tripura",
        "17" => "Meghalaya",
        "18" => "Assam",
        "19" => "West Bengal",
        "20" => "Jharkhand",
        "21" => "Odisha",
        "22" => "Chhattisgarh",
        "23" => "Madhya Pradesh",
        "24" => "Gujarat",
        "25" => "Daman & Diu (former)",
        "26" => "Dadra & Nagar Haveli and Daman & Diu",
        "27" => "Maharashtra",
        "28" => "Andhra Pradesh (former)",
        "29" => "Karnataka",
        "30" => "Goa",
        "31" => "Lakshadweep",
        "32" => "Kerala",
        "33" => "Tamil Nadu",
        "34" => "Puducherry",
        "35" => "Andaman & Nicobar Islands",
        "36" => "Telangana",
        "37" => "Andhra Pradesh",
        "38" => "Ladakh",
        "97" => "Other Territory",
        "99" => "Centre Jurisdiction",
        _ => return None,
    })
}

pub fn verify_document(doc: &ParsedDocument) -> VerificationReport {
    let seller_gstin = validate_gstin(doc.seller_gstin.as_deref());
    let buyer_gstin = validate_gstin(doc.buyer_gstin.as_deref());
    let line_items = check_line_items(&doc.line_items);
    let totals = check_totals(doc);

    let mut statuses = vec![seller_gstin.status, buyer_gstin.status, totals.status];
    statuses.extend(line_items.iter().map(|c| c.status));

    let overall_status = if statuses.contains(&CheckStatus::Fail) {
        CheckStatus::Fail
    } else if statuses.contains(&CheckStatus::Warn) {
        CheckStatus::Warn
    } else if statuses.contains(&CheckStatus::Pass) {
        CheckStatus::Pass
    } else {
        CheckStatus::Skipped
    };

    VerificationReport {
        seller_gstin,
        buyer_gstin,
        line_items,
        totals,
        overall_status,
    }
}

pub fn validate_gstin(raw: Option<&str>) -> GstinCheck {
    let Some(cleaned) = raw
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
    else {
        return GstinCheck {
            value: None,
            format_valid: None,
            checksum_valid: None,
            state_code: None,
            state_name: None,
            status: CheckStatus::Skipped,
            message: "Not present".to_string(),
        };
    };

    let bytes = cleaned.as_bytes();
    if bytes.len() != 15 || !bytes.iter().all(u8::is_ascii_alphanumeric) {
        return GstinCheck {
            value: Some(cleaned),
            format_valid: Some(false),
            checksum_valid: None,
            state_code: None,
            state_name: None,
            status: CheckStatus::Fail,
            message: "GSTIN must be exactly 15 alphanumeric characters.".to_string(),
        };
    }

    let state_code = cleaned[0..2].to_string();
    let state_name = gstin_state_name(&state_code).map(ToOwned::to_owned);
    let pan_valid = bytes[2..7].iter().all(u8::is_ascii_uppercase)
        && bytes[7..11].iter().all(u8::is_ascii_digit)
        && bytes[11].is_ascii_uppercase();
    let entity_valid = bytes[12].is_ascii_alphanumeric() && bytes[12] != b'0';
    let z_valid = bytes[13] == b'Z';

    if state_name.is_none() || !pan_valid || !entity_valid || !z_valid {
        return GstinCheck {
            value: Some(cleaned),
            format_valid: Some(false),
            checksum_valid: None,
            state_code: state_name.as_ref().map(|_| state_code),
            state_name,
            status: CheckStatus::Fail,
            message: "Invalid GSTIN structure (state code, PAN, entity, 'Z', check char)."
                .to_string(),
        };
    }

    let expected = gstin_check_char(&bytes[0..14]);
    let actual = bytes[14] as char;
    let checksum_valid = expected == Some(actual);
    let label = state_name.as_deref().unwrap_or("Unknown");

    GstinCheck {
        value: Some(cleaned),
        format_valid: Some(true),
        checksum_valid: Some(checksum_valid),
        message: if checksum_valid {
            format!("Valid GSTIN ({state_code} · {label}, checksum verified).")
        } else {
            format!(
                "Format OK ({state_code} · {label}), checksum mismatch (expected '{}', got '{actual}').",
                expected.unwrap_or('?')
            )
        },
        state_code: Some(state_code),
        state_name,
        status: if checksum_valid {
            CheckStatus::Pass
        } else {
            CheckStatus::Fail
        },
    }
}

fn gstin_check_char(first_14: &[u8]) -> Option<char> {
    let mut sum = 0usize;
    for (i, &byte) in first_14.iter().enumerate() {
        let code = GSTIN_ALPHABET.iter().position(|&c| c == byte)?;
        let product = code * if i % 2 == 0 { 1 } else { 2 };
        sum += (product / 36) + (product % 36);
    }
    Some(GSTIN_ALPHABET[(36 - (sum % 36)) % 36] as char)
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn approx_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= MATH_TOLERANCE
}

fn check_line_items(items: &[LineItem]) -> Vec<LineItemCheck> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| match (item.quantity, item.unit_price, item.line_total) {
            (Some(qty), Some(price), Some(reported)) => {
                let expected = round2(qty * price);
                let diff = round2(reported - expected);
                let pass = approx_eq(expected, reported);
                LineItemCheck {
                    index,
                    expected_total: Some(expected),
                    reported_total: Some(reported),
                    diff: Some(diff),
                    status: if pass { CheckStatus::Pass } else { CheckStatus::Fail },
                    message: if pass {
                        "qty × unit_price matches line_total".to_string()
                    } else {
                        format!("Expected {expected:.2} (qty × rate), got {reported:.2} ({diff:+.2}).")
                    },
                }
            }
            _ => LineItemCheck {
                index,
                expected_total: item.quantity.zip(item.unit_price).map(|(q, p)| round2(q * p)),
                reported_total: item.line_total,
                diff: None,
                status: CheckStatus::Skipped,
                message: "Missing quantity, unit_price, or line_total".to_string(),
            },
        })
        .collect()
}

fn check_totals(doc: &ParsedDocument) -> TotalsCheck {
    let line_totals: Vec<f64> = doc.line_items.iter().filter_map(|i| i.line_total).collect();
    let sum_of_lines = (!line_totals.is_empty()).then(|| round2(line_totals.iter().sum::<f64>()));

    // Only cross-check implied tax when every row with a line_total also has a tax_rate.
    let items_with_total: Vec<&LineItem> = doc
        .line_items
        .iter()
        .filter(|i| i.line_total.is_some())
        .collect();
    let all_have_tax_rate =
        !items_with_total.is_empty() && items_with_total.iter().all(|i| i.tax_rate.is_some());
    let expected_tax_total = all_have_tax_rate.then(|| {
        let sum: f64 = items_with_total
            .iter()
            .filter_map(|i| i.line_total.zip(i.tax_rate).map(|(lt, r)| lt * r / 100.0))
            .sum();
        round2(sum)
    });

    let expected_grand_total = match (doc.subtotal.or(sum_of_lines), doc.tax_total) {
        (Some(base), Some(tax)) => Some(round2(base + tax)),
        (Some(base), None) => Some(round2(base)),
        _ => None,
    };

    let mut notes = Vec::new();
    let mut status = CheckStatus::Skipped;

    if let (Some(lines_sum), Some(subtotal)) = (sum_of_lines, doc.subtotal) {
        if approx_eq(lines_sum, subtotal) {
            status = CheckStatus::Pass;
            notes.push("Lines match subtotal.".to_string());
        } else {
            status = CheckStatus::Fail;
            notes.push(format!(
                "Line sum ({lines_sum:.2}) ≠ subtotal ({subtotal:.2})."
            ));
        }
    }

    if let (Some(exp_tax), Some(rep_tax)) = (expected_tax_total, doc.tax_total) {
        if approx_eq(exp_tax, rep_tax) {
            if status == CheckStatus::Skipped {
                status = CheckStatus::Pass;
            }
        } else {
            if status != CheckStatus::Fail {
                status = CheckStatus::Warn;
            }
            notes.push(format!(
                "Line tax rates imply {exp_tax:.2}, reported tax is {rep_tax:.2}."
            ));
        }
    }

    if let (Some(expected), Some(reported)) = (expected_grand_total, doc.grand_total) {
        if approx_eq(expected, reported) {
            if status != CheckStatus::Fail && status != CheckStatus::Warn {
                status = CheckStatus::Pass;
            }
            notes.push("Subtotal + tax matches grand total.".to_string());
        } else if let Some(lines_sum) = sum_of_lines
            && doc.subtotal.is_none()
            && approx_eq(lines_sum, reported)
        {
            if status != CheckStatus::Fail {
                status = CheckStatus::Pass;
            }
            notes.push("Line items sum directly to grand total (tax-inclusive).".to_string());
        } else {
            status = CheckStatus::Fail;
            notes.push(format!(
                "Expected grand total ({expected:.2}) ≠ reported ({reported:.2})."
            ));
        }
    }

    if notes.is_empty() {
        notes.push("Not enough numeric totals to verify.".to_string());
    }

    TotalsCheck {
        sum_of_lines,
        reported_subtotal: doc.subtotal,
        expected_tax_total,
        reported_tax_total: doc.tax_total,
        expected_grand_total,
        reported_grand_total: doc.grand_total,
        status,
        message: notes.join(" "),
    }
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_valid_gstin(prefix_14: &str) -> String {
        let check = gstin_check_char(prefix_14.as_bytes()).expect("valid prefix");
        format!("{prefix_14}{check}")
    }

    #[test]
    fn validates_gstin_format_state_and_checksum() {
        let valid = make_valid_gstin("27AAPFU0939F1Z");
        let ok = validate_gstin(Some(&valid));
        assert_eq!(ok.status, CheckStatus::Pass);
        assert_eq!(ok.state_code.as_deref(), Some("27"));
        assert_eq!(ok.state_name.as_deref(), Some("Maharashtra"));

        let bad_char = if valid.ends_with('A') { 'B' } else { 'A' };
        let bad = validate_gstin(Some(&format!("{}{bad_char}", &valid[..14])));
        assert_eq!(bad.status, CheckStatus::Fail);
        assert_eq!(bad.checksum_valid, Some(false));

        assert_eq!(
            validate_gstin(Some("98AAPFU0939F1Z5")).status,
            CheckStatus::Fail
        );
        assert_eq!(validate_gstin(None).status, CheckStatus::Skipped);
    }

    #[test]
    fn parses_formatted_numeric_strings_gracefully() {
        let raw = r#"```json
        {
          "document_type": "Tax Invoice",
          "subtotal": "₹1,500.00",
          "tax_total": "270.00",
          "grand_total": "INR 1,770.00",
          "line_items": [
            { "description": "Sensor", "quantity": "2", "unit_price": "₹750", "tax_rate": "18%", "line_total": "1,500.00" }
          ]
        }
        ```"#;
        let doc = parse_model_json(raw).expect("should parse currency strings");
        assert_eq!(doc.subtotal, Some(1500.0));
        assert_eq!(doc.grand_total, Some(1770.0));
        assert_eq!(doc.line_items[0].tax_rate, Some(18.0));
        assert_eq!(verify_document(&doc).overall_status, CheckStatus::Pass);
        assert_eq!(extract_first_number("Rs. 500"), Some(500.0));
        assert_eq!(extract_first_number("No. 2"), Some(2.0));
        assert_eq!(extract_first_number("10-12"), Some(10.0));
        assert_eq!(extract_first_number("₹1,500.50"), Some(1500.5));
        assert_eq!(extract_first_number("-45.25"), Some(-45.25));
        assert_eq!(extract_first_number(".75"), Some(0.75));
        assert_eq!(extract_first_number("18%"), Some(18.0));
        assert_eq!(extract_first_number("Rs."), None);
        assert_eq!(extract_first_number("N/A"), None);
    }

    #[test]
    fn skips_tax_rate_warn_when_rows_are_partial() {
        let doc = ParsedDocument {
            subtotal: Some(1500.0),
            tax_total: Some(270.0),
            grand_total: Some(1770.0),
            line_items: vec![
                LineItem {
                    description: "Item 1".to_string(),
                    quantity: Some(1.0),
                    unit_price: Some(1000.0),
                    line_total: Some(1000.0),
                    tax_rate: Some(18.0),
                    hsn_sac: None,
                    model: None,
                    make: None,
                    unit: None,
                },
                LineItem {
                    description: "Item 2 (missing tax_rate)".to_string(),
                    quantity: Some(1.0),
                    unit_price: Some(500.0),
                    line_total: Some(500.0),
                    tax_rate: None,
                    hsn_sac: None,
                    model: None,
                    make: None,
                    unit: None,
                },
            ],
            ..Default::default()
        };
        let report = verify_document(&doc);
        assert_eq!(report.totals.expected_tax_total, None);
        assert_eq!(report.totals.status, CheckStatus::Pass);
    }

    #[test]
    fn supports_historical_gstin_state_codes() {
        let code_25 = make_valid_gstin("25AAPFU0939F1Z");
        let code_28 = make_valid_gstin("28AAPFU0939F1Z");
        assert_eq!(validate_gstin(Some(&code_25)).status, CheckStatus::Pass);
        assert_eq!(validate_gstin(Some(&code_28)).status, CheckStatus::Pass);
    }

    #[tokio::test]
    async fn rejects_unsafe_gemini_model_name() {
        let client = build_http_client();
        let config = ParserConfig {
            gemini_api_key: Some("fake-key".to_string()),
            gemini_model: "gemini-3.5-flash-lite/../../evil".to_string(),
            ollama_url: "http://localhost:11434".to_string(),
            ollama_model: "qwen2.5vl:7b".to_string(),
            default_provider: Provider::Gemini,
        };
        let err = extract_document(
            &client,
            &config,
            Provider::Gemini,
            DocPreset::Auto,
            b"%PDF-1.4".to_vec(),
            "application/pdf",
        )
        .await
        .err()
        .expect("should reject unsafe model name");
        assert!(matches!(err, ParseError::BadInput(_)));
    }

    #[test]
    fn flags_tax_rate_discrepancy_as_warn_and_total_mismatch_as_fail() {
        let mut doc = ParsedDocument {
            subtotal: Some(1000.0),
            tax_total: Some(120.0),
            grand_total: Some(1120.0),
            line_items: vec![LineItem {
                description: "Widget".to_string(),
                quantity: Some(2.0),
                unit_price: Some(500.0),
                line_total: Some(1000.0),
                hsn_sac: None,
                model: None,
                make: None,
                unit: Some("pcs".to_string()),
                tax_rate: Some(18.0),
            }],
            ..Default::default()
        };

        // Line tax rate says 180, reported tax is 120 -> Warn
        assert_eq!(verify_document(&doc).totals.status, CheckStatus::Warn);

        // Break grand total -> Fail
        doc.grand_total = Some(999.0);
        assert_eq!(verify_document(&doc).overall_status, CheckStatus::Fail);
    }

    #[tokio::test]
    async fn rejects_pdf_for_ollama_provider() {
        let client = build_http_client();
        let config = ParserConfig::from_env();
        let err = extract_document(
            &client,
            &config,
            Provider::Ollama,
            DocPreset::Auto,
            b"%PDF-1.4".to_vec(),
            "application/pdf",
        )
        .await
        .err()
        .expect("should reject PDF for Ollama");
        assert!(matches!(err, ParseError::BadInput(_)));
    }
}
