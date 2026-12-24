use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use ureq::Agent;

use crate::aozora::{parse_aozora, read_aozora_zip};
use crate::epub::build_epub;
use crate::google::{google_request_body, google_requests, parse_google_response};
use crate::ssml::SynthesisRequest;
use crate::Error;

/// 合成を頼む宛先。Google Cloud TTS の v1beta1 の `text:synthesize` である。
/// `<mark>` の時刻を返させる `enableTimePointing` は v1beta1 にだけある（記憶による。この環境からは文書と照らし合わせていない）。
const GOOGLE_TTS_ENDPOINT: &str = "https://texttospeech.googleapis.com/v1beta1/text:synthesize";

const API_KEY_HEADER: &str = "x-goog-api-key";
const TIMEOUT: Duration = Duration::from_secs(300);
/// 応答の本体の長さの上限（バイト）。1 回の SSML の上限に収まる文を読んだ mp3 を、base64 にしても収まる長さにする。
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const JSON_EXTENSION: &str = "json";
const PARTIAL_EXTENSION: &str = "json.part";

/// Google Cloud TTS に合成を頼む相手。
pub struct GoogleTts {
    agent: Agent,
    endpoint: String,
    api_key: String,
}

impl GoogleTts {
    /// Google Cloud TTS に、環境変数（`HTTPS_PROXY`・`NO_PROXY`）のプロキシを通して頼む。
    /// `api_key` は `x-goog-api-key` のヘッダの値として送る。
    pub fn new(api_key: &str) -> Self {
        let agent = Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        GoogleTts {
            agent,
            endpoint: GOOGLE_TTS_ENDPOINT.into(),
            api_key: api_key.into(),
        }
    }

    /// `endpoint` に、プロキシを通さずに頼む。テストの偽のサーバーに向ける。
    pub fn with_endpoint(endpoint: &str, api_key: &str) -> Self {
        let agent = Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        GoogleTts {
            agent,
            endpoint: endpoint.into(),
            api_key: api_key.into(),
        }
    }

    /// リクエスト `request` の合成を頼み、応答の本体を返す。
    fn synthesize(&self, request: &SynthesisRequest) -> Result<String, Error> {
        let failed = |reason: String| Error::Synthesis {
            request: request.name.clone(),
            reason,
        };
        let mut response = self
            .agent
            .post(&self.endpoint)
            .header(API_KEY_HEADER, &self.api_key)
            .content_type("application/json")
            .send(google_request_body(request))
            .map_err(|e| failed(e.to_string()))?;
        let status = response.status();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_string()
            .map_err(|e| failed(e.to_string()))?;
        if !status.is_success() {
            return Err(failed(format!("{status}：{}", error_message(&body))));
        }
        Ok(body)
    }
}

/// Google の誤りの応答（`{"error": {"message": ...}}`）の `message`。読めなければ本体をそのまま返す。
fn error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.to_string())
}

/// 青空文庫の zip `source_zip` から EPUB を作る。リクエストごとの応答を `responses_dir` の `<リクエストの名前>.json` に保存する。
/// 応答がすでに保存されたリクエストは合成を頼まず、保存した応答を使う。
/// 合成に失敗したら、そこで止めて `Error::Synthesis` を返す。それまでに保存した応答は残る。
/// `modified` は OPF の `dcterms:modified` の値（`CCYY-MM-DDThh:mm:ssZ`）である。
pub fn build_book(
    source_zip: &[u8],
    tts: &GoogleTts,
    responses_dir: &Path,
    modified: &str,
) -> Result<Vec<u8>, Error> {
    let book = parse_aozora(&read_aozora_zip(source_zip)?);
    let requests = google_requests(&book)?;
    fs::create_dir_all(responses_dir).map_err(|e| io_error(responses_dir, e))?;
    let mut syntheses = HashMap::new();
    for request in &requests {
        let path = responses_dir.join(format!("{}.{JSON_EXTENSION}", request.name));
        let (text, fresh) = match fs::read_to_string(&path) {
            Ok(text) => (text, false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (tts.synthesize(request)?, true),
            Err(e) => return Err(io_error(&path, e)),
        };
        let synthesis = parse_google_response(&request.name, &text)?;
        if fresh {
            save(&path, &text)?;
        }
        syntheses.insert(request.name.clone(), synthesis);
    }
    build_epub(&book, &requests, &syntheses, modified)
}

/// 途中で止まっても、読めない応答が `<名前>.json` として残らないよう、別の名前に書いてから移す。
fn save(path: &Path, text: &str) -> Result<(), Error> {
    let partial: PathBuf = path.with_extension(PARTIAL_EXTENSION);
    fs::write(&partial, text).map_err(|e| io_error(&partial, e))?;
    fs::rename(&partial, path).map_err(|e| io_error(path, e))
}

fn io_error(path: &Path, e: std::io::Error) -> Error {
    Error::Io(format!("{}：{e}", path.display()))
}
