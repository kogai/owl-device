//! 統合テストが共に使う、SSML の `<mark>` の読み取り・EPUB の読み取り・Google Cloud TTS の偽のサーバー。

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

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
    timed_response(ssml, audio, |i, _| i as u32 * step_ms)
}

/// SSML の `<mark>` に、`time(i, count)` の時刻（ミリ秒）を返した応答をまねる。`i` は何番目の `<mark>` か（0 から）、`count` は `<mark>` の数である。0 秒の時刻は省く。
fn timed_response(ssml: &str, audio: &[u8], time: impl Fn(usize, usize) -> u32) -> String {
    let names = marks(ssml);
    let timepoints: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, mark)| match time(i, names.len()) {
            0 => json!({ "markName": mark }),
            ms => json!({ "markName": mark, "timeSeconds": f64::from(ms) / 1000.0 }),
        })
        .collect();
    response(audio, timepoints)
}

fn response(audio: &[u8], timepoints: Vec<Value>) -> String {
    json!({
        "audioContent": base64::engine::general_purpose::STANDARD.encode(audio),
        "timepoints": timepoints,
        "audioConfig": { "audioEncoding": "MP3" },
    })
    .to_string()
}

/// 青空文庫の配り方と同じく、Shift_JIS にした `source` を 1 つのテキストのファイルとして入れた zip。
pub fn zip_of(source: &str) -> Vec<u8> {
    let (encoded, _, _) = encoding_rs::SHIFT_JIS.encode(source);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("book.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&encoded).unwrap();
    zip.finish().unwrap().into_inner()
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

/// 偽のサーバーが受けた 1 つのリクエスト。
#[derive(Debug, Clone)]
pub struct Received {
    pub method: String,
    pub path: String,
    pub api_key: Option<String>,
    pub body: String,
}

/// 偽のサーバーの答え方。
#[derive(Debug, Clone, Copy)]
pub enum Reply {
    /// SSML の `<mark>` に `step_ms` おきの時刻を返し、音声には SSML のバイト列を返す。
    Synthesize { step_ms: u32 },
    /// この状態の番号と、Google の形の誤りの JSON を返す。
    Status(u16),
    /// JSON として読めない本体を、200 で返す。
    Garbage,
    /// `timepoints` のない応答を、200 で返す。
    WithoutTimepoints,
    /// `<mark>` の時刻が、後の `<mark>` ほど早い応答を、200 で返す。
    Reversed,
    /// 文の `<mark>` をすべて 0 秒にし、最後の `<mark>` だけに 1 秒を返す応答を、200 で返す。
    ZeroUntilEnd,
}

/// Google Cloud TTS の `text:synthesize` をまねる、127.0.0.1 の HTTP のサーバー。
pub struct FakeTts {
    /// `text:synthesize` の URL。
    pub endpoint: String,
    received: Arc<Mutex<Vec<Received>>>,
}

impl FakeTts {
    /// `reply` は、受けたリクエストの番号（0 から）から答え方を決める。
    pub fn start(reply: fn(usize) -> Reply) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://{}/v1beta1/text:synthesize",
            listener.local_addr().unwrap()
        );
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&received);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let request = read_request(&stream);
                let index = {
                    let mut log = log.lock().unwrap();
                    log.push(request.clone());
                    log.len() - 1
                };
                let ssml = || {
                    let body: Value = serde_json::from_str(&request.body).unwrap();
                    body["input"]["ssml"].as_str().unwrap().to_string()
                };
                let (status, body) = match reply(index) {
                    Reply::Synthesize { step_ms } => {
                        let ssml = ssml();
                        (200, fake_response(&ssml, ssml.as_bytes(), step_ms))
                    }
                    Reply::WithoutTimepoints => (200, response(ssml().as_bytes(), Vec::new())),
                    Reply::Reversed => {
                        let ssml = ssml();
                        let reversed = |i, count| (count - i) as u32 * 500;
                        (200, timed_response(&ssml, ssml.as_bytes(), reversed))
                    }
                    Reply::ZeroUntilEnd => {
                        let ssml = ssml();
                        let end_only = |i, count| if i + 1 == count { 1000 } else { 0 };
                        (200, timed_response(&ssml, ssml.as_bytes(), end_only))
                    }
                    Reply::Status(status) => (
                        status,
                        json!({ "error": { "code": status, "message": "偽の誤り" } }).to_string(),
                    ),
                    Reply::Garbage => (200, "{".to_string()),
                };
                respond(&mut stream, status, "application/json", body.as_bytes());
            }
        });
        FakeTts { endpoint, received }
    }

    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

/// 決まったファイルを GET に返す、127.0.0.1 の HTTP のサーバー。青空文庫の本文の zip の置き場をまねる。
pub struct FakeSource {
    pub url: String,
    received: Arc<Mutex<Vec<Received>>>,
}

impl FakeSource {
    /// `status` が 200 なら `file` を、ほかの番号なら空の本体を返す。
    pub fn start(status: u16, file: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/cards/book.zip", listener.local_addr().unwrap());
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&received);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                log.lock().unwrap().push(read_request(&stream));
                let body: &[u8] = if status == 200 { &file } else { &[] };
                respond(&mut stream, status, "application/zip", body);
            }
        });
        FakeSource { url, received }
    }

    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
}

fn read_request(stream: &TcpStream) -> Received {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap().to_string();
    let path = parts.next().unwrap().to_string();
    let (mut length, mut api_key) = (0, None);
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':').unwrap();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap(),
            "x-goog-api-key" => api_key = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    Received {
        method,
        path,
        api_key,
        body: String::from_utf8(body).unwrap(),
    }
}
