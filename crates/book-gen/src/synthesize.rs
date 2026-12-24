use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::aozora::{parse_aozora, read_aozora_zip};
use crate::epub::build_epub;
use crate::fetch::HttpClient;
use crate::google::{google_request_body, google_requests, parse_google_response};
use crate::ssml::{SynthesisRequest, END_MARK};
use crate::{Error, Synthesis};

/// 合成を頼む宛先。Google Cloud TTS の v1beta1 の `text:synthesize` である。
/// `<mark>` の時刻を返させる `enableTimePointing` は v1beta1 にだけあると見込む（推測。リファレンスの URL と照らしていない）。
const GOOGLE_TTS_ENDPOINT: &str = "https://texttospeech.googleapis.com/v1beta1/text:synthesize";

const API_KEY_HEADER: &str = "x-goog-api-key";
/// 応答の本体の長さの上限（バイト）。1 回の SSML の上限に収まる文を読んだ mp3 を、base64 にしても収まる長さにする。
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const JSON_EXTENSION: &str = "json";
/// 書きかけのファイルの名前に足す拡張子。
const PARTIAL_EXTENSION: &str = "part";

/// リクエストを受けて合成を頼み、Google Cloud TTS の `text:synthesize` の形の応答の本体を返す相手。
pub trait Synthesizer {
    /// リクエスト `request` の合成を頼み、応答の本体を返す。
    fn synthesize(&self, request: &SynthesisRequest) -> Result<String, Error>;
}

/// Google Cloud TTS に合成を頼む相手。
pub struct GoogleTts {
    client: HttpClient,
    endpoint: String,
    api_key: String,
}

impl GoogleTts {
    /// Google Cloud TTS に、`client` で頼む。`api_key` は `x-goog-api-key` のヘッダの値として送る。
    pub fn new(client: &HttpClient, api_key: &str) -> Self {
        GoogleTts {
            client: client.clone(),
            endpoint: GOOGLE_TTS_ENDPOINT.into(),
            api_key: api_key.into(),
        }
    }

    /// `endpoint` に、プロキシを通さずに頼む。テストの偽のサーバーに向ける。
    pub fn with_endpoint(endpoint: &str, api_key: &str) -> Self {
        GoogleTts {
            client: HttpClient::direct(),
            endpoint: endpoint.into(),
            api_key: api_key.into(),
        }
    }
}

impl Synthesizer for GoogleTts {
    fn synthesize(&self, request: &SynthesisRequest) -> Result<String, Error> {
        let failed = |reason: String| Error::Synthesis {
            request: request.name.clone(),
            reason,
        };
        let mut response = self
            .client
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

/// 青空文庫の zip `source_zip` から EPUB を作る。リクエストごとに、送ったリクエストの本体と応答を `responses_dir` の `<リクエストの名前>.json` に保存する。
/// 同じ本体のリクエストの応答がすでに保存されていれば、合成を頼まず、保存した応答を使う。本体が違えば頼み直して保存し直す。
/// 文と `END_MARK` の `<mark>` の時刻がそろわない応答や、時刻が本文の順に進まない応答は保存せず、`Error::MissingMark` か `Error::MarksOutOfOrder` を返す。
/// 合成に失敗したら、そこで止めて `Error::Synthesis` を返す。それまでに保存した応答は残る。
/// `modified` は OPF の `dcterms:modified` の値（`CCYY-MM-DDThh:mm:ssZ`）である。
pub fn build_book(
    source_zip: &[u8],
    synthesizer: &impl Synthesizer,
    responses_dir: &Path,
    modified: &str,
) -> Result<Vec<u8>, Error> {
    let book = parse_aozora(&read_aozora_zip(source_zip)?);
    let requests = google_requests(&book)?;
    fs::create_dir_all(responses_dir).map_err(|e| io_error(responses_dir, e))?;
    let mut syntheses = HashMap::new();
    for request in &requests {
        let path = responses_dir.join(format!("{}.{JSON_EXTENSION}", request.name));
        let body = google_request_body(request);
        let synthesis = match saved_response(&path, &body)? {
            Some(text) => parse_google_response(&request.name, &text)?,
            None => {
                let text = synthesizer.synthesize(request)?;
                let synthesis = parse_google_response(&request.name, &text)?;
                check_marks(request, &synthesis)?;
                let record = json!({ "request": body, "response": text }).to_string();
                save(&path, record.as_bytes())?;
                synthesis
            }
        };
        syntheses.insert(request.name.clone(), synthesis);
    }
    build_epub(&book, &requests, &syntheses, modified)
}

/// `path` に保存した応答のうち、リクエストの本体が `body` のものを返す。ないか、本体が違うか、読めなければ `None` を返す。
fn saved_response(path: &Path, body: &str) -> Result<Option<String>, Error> {
    let Some(bytes) = read_if_exists(path)? else {
        return Ok(None);
    };
    let record: Value = match serde_json::from_slice(&bytes) {
        Ok(record) => record,
        Err(_) => return Ok(None),
    };
    Ok(
        match (record["request"].as_str(), record["response"].as_str()) {
            (Some(saved), Some(response)) if saved == body => Some(response.to_string()),
            _ => None,
        },
    )
}

/// 文と `END_MARK` の `<mark>` の時刻がすべてあり、本文の順に前へ戻らないことを確かめる。
/// 長さが 0 の区間は拒まず、EPUB を作るときに扱う。
fn check_marks(request: &SynthesisRequest, synthesis: &Synthesis) -> Result<(), Error> {
    let mut previous = 0;
    let marks = request.sentence_ids.iter().map(String::as_str);
    for mark in marks.chain([END_MARK]) {
        let time = *synthesis
            .marks
            .get(mark)
            .ok_or_else(|| Error::MissingMark {
                request: request.name.clone(),
                mark: mark.into(),
            })?;
        if time < previous {
            return Err(Error::MarksOutOfOrder {
                request: request.name.clone(),
                mark: mark.into(),
            });
        }
        previous = time;
    }
    Ok(())
}

/// `path` のファイルの中身を返す。ファイルがなければ `None` を返す。
pub(crate) fn read_if_exists(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(path, e)),
    }
}

/// 途中で止まっても、書きかけのファイルが `path` として残らないよう、別の名前に書いてから移す。
pub(crate) fn save(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut partial = OsString::from(path);
    partial.push(format!(".{PARTIAL_EXTENSION}"));
    let partial = PathBuf::from(partial);
    fs::write(&partial, bytes).map_err(|e| io_error(&partial, e))?;
    fs::rename(&partial, path).map_err(|e| io_error(path, e))
}

pub(crate) fn io_error(path: &Path, e: std::io::Error) -> Error {
    Error::Io(format!("{}：{e}", path.display()))
}
