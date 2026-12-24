use std::collections::HashMap;

use base64::Engine;
use serde_json::{json, Value};

use crate::aozora::Book;
use crate::ssml::{pack, Dialect, SynthesisRequest};
use crate::{escape, AudioFormat, Error, Synthesis};

/// Google Cloud TTS が 1 回のリクエストで受ける SSML の長さの上限（バイト）。タグも数に入る。
/// 値は Cloud Text-to-Speech の「Quotas and limits」の頁（https://cloud.google.com/text-to-speech/quotas）で確かめていない。
pub const GOOGLE_SSML_MAX_BYTES: usize = 5_000;

/// Google Cloud TTS に合成させる音声の形式。
const GOOGLE_AUDIO_FORMAT: AudioFormat = AudioFormat::Mp3;

/// 読み上げの声の言語。
const VOICE_LANGUAGE: &str = "ja-JP";

/// 本を、Google Cloud TTS（v1beta1 の `text:synthesize`）のリクエストに分ける。文ごとに `<mark>` を置く。
/// 各リクエストの SSML は `GOOGLE_SSML_MAX_BYTES` に収まる。1 つの文だけで超えるときは `Error::SentenceTooLong` を返す。
pub fn google_requests(book: &Book) -> Result<Vec<SynthesisRequest>, Error> {
    pack(
        book,
        &Dialect {
            open: "<speak>".into(),
            close: "</speak>".into(),
            mark: |name| format!("<mark name=\"{}\"/>", escape(name)),
            max_bytes: GOOGLE_SSML_MAX_BYTES,
            max_spoken_chars: usize::MAX,
        },
    )
}

/// Google Cloud TTS に送るリクエストの本体の JSON。文ごとの `<mark>` の時刻を返させる。
pub fn google_request_body(request: &SynthesisRequest) -> String {
    json!({
        "input": { "ssml": request.ssml },
        "voice": { "languageCode": VOICE_LANGUAGE },
        "audioConfig": { "audioEncoding": audio_encoding(GOOGLE_AUDIO_FORMAT) },
        "enableTimePointing": ["SSML_MARK"],
    })
    .to_string()
}

/// 音声の形式の、Google Cloud TTS の `AudioEncoding` での名前。
fn audio_encoding(format: AudioFormat) -> &'static str {
    match format {
        AudioFormat::Mp3 => "MP3",
    }
}

/// リクエスト `request` への Google Cloud TTS の応答の JSON から、音声（`audioContent`）と、
/// `<mark>` の名前ごとの時刻（`timepoints`）を取り出す。
pub fn parse_google_response(request: &str, text: &str) -> Result<Synthesis, Error> {
    let invalid = |reason: &str| Error::InvalidResponse {
        request: request.into(),
        reason: reason.into(),
    };
    let json: Value = serde_json::from_str(text).map_err(|e| invalid(&e.to_string()))?;
    let audio = json["audioContent"]
        .as_str()
        .ok_or_else(|| invalid("audioContent がない"))?;
    let audio = base64::engine::general_purpose::STANDARD
        .decode(audio)
        .map_err(|e| invalid(&e.to_string()))?;
    let mut marks = HashMap::new();
    for point in json["timepoints"].as_array().into_iter().flatten() {
        let mark = point["markName"]
            .as_str()
            .ok_or_else(|| invalid("markName のない timepoint がある"))?;
        // proto3 の JSON は既定値を省くので、0 秒の timepoint は timeSeconds を持たないことがある。
        let seconds = point["timeSeconds"].as_f64().unwrap_or(0.0);
        marks.insert(mark.to_string(), (seconds * 1000.0).round() as u32);
    }
    Ok(Synthesis {
        audio,
        format: GOOGLE_AUDIO_FORMAT,
        marks,
    })
}
