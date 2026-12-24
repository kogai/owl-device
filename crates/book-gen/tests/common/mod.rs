//! 統合テストが共に使う、SSML の `<mark>` の読み取り・合成の応答のまね・EPUB の読み取り。

#![allow(dead_code)]

use std::io::{Cursor, Read};

use base64::Engine;
use serde_json::{json, Value};
use zip::ZipArchive;

/// SSML の `<mark>` の名前を、出てくる順に返す。
pub fn marks(ssml: &str) -> Vec<String> {
    ssml.split("<mark name=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().to_string())
        .collect()
}

/// SSML の `<mark>` に、`step_ms` おきの時刻を返した応答をまねる。0 秒の時刻は、proto3 の JSON と同じく省く。
pub fn fake_response(ssml: &str, audio: &[u8], step_ms: u32) -> String {
    let timepoints: Vec<Value> = marks(ssml)
        .iter()
        .enumerate()
        .map(|(i, mark)| match i {
            0 => json!({ "markName": mark }),
            _ => json!({ "markName": mark, "timeSeconds": f64::from(i as u32 * step_ms) / 1000.0 }),
        })
        .collect();
    json!({
        "audioContent": base64::engine::general_purpose::STANDARD.encode(audio),
        "timepoints": timepoints,
        "audioConfig": { "audioEncoding": "MP3" },
    })
    .to_string()
}

pub type Epub = ZipArchive<Cursor<Vec<u8>>>;

pub fn open_epub(bytes: Vec<u8>) -> Epub {
    ZipArchive::new(Cursor::new(bytes)).unwrap()
}

pub fn entry(epub: &mut Epub, name: &str) -> String {
    String::from_utf8(entry_bytes(epub, name)).unwrap()
}

pub fn entry_bytes(epub: &mut Epub, name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    epub.by_name(name)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

/// SMIL の `<par>` の 1 つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Par {
    pub text: String,
    pub audio: String,
    pub begin: String,
    pub end: String,
}

/// SMIL の `<par>` を、本文の順に読む。
pub fn smil_pars(smil: &str) -> Vec<Par> {
    let doc = roxmltree::Document::parse(smil).unwrap();
    doc.descendants()
        .filter(|n| n.has_tag_name("par"))
        .map(|par| {
            let child = |tag: &str| par.children().find(|n| n.has_tag_name(tag)).unwrap();
            let (text, audio) = (child("text"), child("audio"));
            Par {
                text: text.attribute("src").unwrap().into(),
                audio: audio.attribute("src").unwrap().into(),
                begin: audio.attribute("clipBegin").unwrap().into(),
                end: audio.attribute("clipEnd").unwrap().into(),
            }
        })
        .collect()
}
