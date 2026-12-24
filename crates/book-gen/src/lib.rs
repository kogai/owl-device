//! 青空文庫のテキストから、Google Cloud TTS で合成した音声と Media Overlays（SMIL）の付いた EPUB 3 を作る。
//! 本文の zip を取り、テキストを章と文に分け、文ごとに `<mark>` を付けた合成のリクエストを作り、合成を頼んで応答を保存し、保存した応答から EPUB をまとめる。

mod aozora;
mod epub;
mod fetch;
mod files;
mod google;
mod http;
mod ssml;
mod synthesize;

use std::collections::HashMap;
use std::fmt;

pub use aozora::{
    parse_aozora, read_aozora_zip, Book, Chapter, Paragraph, ParagraphKind, Segment, Sentence,
};
pub use epub::build_epub;
pub use fetch::fetch_source;
pub use google::{
    google_request_body, google_requests, parse_google_response, GOOGLE_SSML_MAX_BYTES,
};
pub use http::HttpClient;
pub use ssml::{SynthesisRequest, END_MARK};
pub use synthesize::{build_book, GoogleTts, Synthesizer};

/// 1 つのリクエストの合成の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Synthesis {
    /// 形式が `format` の音声。
    pub audio: Vec<u8>,
    pub format: AudioFormat,
    /// SSML の `<mark>` の名前ごとの、音声の中の時刻（ミリ秒）。
    pub marks: HashMap<String, u32>,
}

/// 合成した音声の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Mp3,
}

impl AudioFormat {
    /// EPUB の中の音声のファイルの拡張子。
    pub(crate) fn file_extension(self) -> &'static str {
        match self {
            AudioFormat::Mp3 => "mp3",
        }
    }

    /// EPUB の manifest に書く音声のメディアタイプ。
    pub(crate) fn media_type(self) -> &'static str {
        match self {
            AudioFormat::Mp3 => "audio/mpeg",
        }
    }
}

/// 本を作れなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// 青空文庫の zip を読めない。
    SourceZip(String),
    /// 1 つの文だけで、合成のリクエストのバイト数の上限を超える。
    SentenceTooLong { chapter: String, sentence: String },
    /// リクエストの合成の結果がない。
    MissingResponse(String),
    /// 合成の結果を読めない。
    InvalidResponse { request: String, reason: String },
    /// 合成の結果に、文の `<mark>` の時刻がない。
    MissingMark { request: String, mark: String },
    /// 文の区間の終わりが始まりより前である。
    ReversedClip {
        request: String,
        /// 文の id。
        mark: String,
    },
    /// 合成の結果の `<mark>` の時刻が、本文の順に並べると前へ戻る。
    MarksOutOfOrder {
        /// リクエストの名前。
        request: String,
        /// 前の <mark> より早い時刻の `<mark>` の名前。
        mark: String,
    },
    /// 合成の結果の最初の文の `<mark>` と `END_MARK` の時刻が同じで、リクエストの全体の長さが 0 である。
    ZeroLengthResponse(String),
    /// EPUB の zip を書けない。
    Zip(String),
    /// 本文の zip を取れない。
    Fetch { url: String, reason: String },
    /// 本のフォルダに、別の URL から取った本文の zip がある。
    SourceUrlChanged {
        /// 本のフォルダの本文の zip を取った URL。
        saved: String,
        /// 今回渡された URL。
        requested: String,
    },
    /// 合成を頼めないか、合成のサービスが失敗を返した。
    Synthesis {
        /// リクエストの名前。
        request: String,
        /// 失敗の理由。
        reason: String,
    },
    /// 本のフォルダのファイルを読み書きできない。
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::SourceZip(reason) => write!(f, "青空文庫の zip を読めない：{reason}"),
            Error::SentenceTooLong { chapter, sentence } => write!(
                f,
                "{chapter} の {sentence} が 1 つで合成のリクエストの上限を超える"
            ),
            Error::MissingResponse(request) => write!(f, "{request} の合成の結果がない"),
            Error::InvalidResponse { request, reason } => {
                write!(f, "{request} の合成の結果を読めない：{reason}")
            }
            Error::MissingMark { request, mark } => {
                write!(f, "{request} の合成の結果に {mark} の時刻がない")
            }
            Error::ReversedClip { request, mark } => {
                write!(f, "{request} の {mark} の区間の終わりが始まりより前である")
            }
            Error::MarksOutOfOrder { request, mark } => {
                write!(
                    f,
                    "{request} の合成の結果で {mark} の時刻が前の <mark> より早い"
                )
            }
            Error::ZeroLengthResponse(request) => {
                write!(f, "{request} の合成の結果の長さが 0 である")
            }
            Error::Zip(reason) => write!(f, "EPUB を書けない：{reason}"),
            Error::Fetch { url, reason } => write!(f, "{url} を取れない：{reason}"),
            Error::SourceUrlChanged { saved, requested } => write!(
                f,
                "本のフォルダには {saved} から取った本文がある。{requested} の本は別の識別名で作る"
            ),
            Error::Synthesis { request, reason } => {
                write!(f, "{request} の合成に失敗した：{reason}")
            }
            Error::Io(reason) => write!(f, "ファイルを読み書きできない：{reason}"),
        }
    }
}

/// 章の XHTML・SMIL と、その章の音声の名前の頭。`chapter` は 0 から数える。
fn chapter_name(chapter: usize) -> String {
    format!("chapter-{:03}", chapter + 1)
}

/// 章の中の文の id。XHTML の `id` と SSML の `<mark>` の名前を兼ねる。`index` は章の中で 0 から数える。
fn sentence_id(index: usize) -> String {
    format!("s{}", index + 1)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
