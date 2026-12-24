//! 統合テスト：架空の本の zip から、Google Cloud TTS をまねた 127.0.0.1 の偽のサーバーに合成を頼み、応答を保存して EPUB を作る。
//! 送ったリクエストの中身と、途中で止まったあとに保存済みの応答を使ってやり直せることを確かめる。

mod common;

use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;

use book_gen::{build_book, google_request_body, google_requests, parse_aozora, Error, GoogleTts};
use common::{entry, entry_bytes, open_epub, smil_pars, FakeTts, Reply};

/// 章が 3 つあり、合成のリクエストが 3 つになる架空の本。
const SOURCE: &str = "\
架空の本
架空の著者

　僕は港の灯台守である。僕は猫を飼っている。
［＃３字下げ］第一章［＃「第一章」は大見出し］
　灯台に登る。
［＃３字下げ］第二章［＃「第二章」は大見出し］
　短い。
底本：「架空の本」架空の文庫
";
const REQUESTS: [&str; 3] = ["chapter-001-001", "chapter-002-001", "chapter-003-001"];
const API_KEY: &str = "fake-key";
const MODIFIED: &str = "2026-12-24T00:00:00Z";

fn source_zip() -> Vec<u8> {
    let (encoded, _, _) = encoding_rs::SHIFT_JIS.encode(SOURCE);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("book.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&encoded).unwrap();
    zip.finish().unwrap().into_inner()
}

/// テストごとの、空の応答のフォルダ。
fn responses_dir(test: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn saved(dir: &PathBuf) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn each_request_is_posted_with_the_key_and_the_epub_follows_the_timepoints() {
    let server = FakeTts::start(|_| Reply::Synthesize { step_ms: 500 });
    let dir = responses_dir("posted");
    let tts = GoogleTts::with_endpoint(&server.endpoint, API_KEY);

    let mut epub = open_epub(build_book(&source_zip(), &tts, &dir, MODIFIED).unwrap());

    let received = server.received();
    let requests = google_requests(&parse_aozora(SOURCE)).unwrap();
    assert_eq!(received.len(), requests.len());
    for (got, request) in received.iter().zip(&requests) {
        assert_eq!(got.method, "POST");
        assert_eq!(got.path, "/v1beta1/text:synthesize");
        assert_eq!(got.api_key.as_deref(), Some(API_KEY));
        assert_eq!(got.body, google_request_body(request));
    }
    let names: Vec<String> = REQUESTS.iter().map(|n| format!("{n}.json")).collect();
    assert_eq!(saved(&dir), names);

    let pars = smil_pars(&entry(&mut epub, "EPUB/chapter-001.smil"));
    let clips: Vec<(&str, &str)> = pars
        .iter()
        .map(|p| (p.begin.as_str(), p.end.as_str()))
        .collect();
    assert_eq!(
        clips,
        [
            ("0:00:00.000", "0:00:00.500"),
            ("0:00:00.500", "0:00:01.000")
        ]
    );
    assert_eq!(
        entry_bytes(&mut epub, "EPUB/chapter-001-001.mp3"),
        requests[0].ssml.as_bytes()
    );
}

#[test]
fn saved_responses_are_reused_without_requests() {
    let dir = responses_dir("reused");
    let first = FakeTts::start(|_| Reply::Synthesize { step_ms: 500 });
    let epub = build_book(
        &source_zip(),
        &GoogleTts::with_endpoint(&first.endpoint, API_KEY),
        &dir,
        MODIFIED,
    )
    .unwrap();

    let second = FakeTts::start(|_| Reply::Status(500));
    let again = build_book(
        &source_zip(),
        &GoogleTts::with_endpoint(&second.endpoint, API_KEY),
        &dir,
        MODIFIED,
    )
    .unwrap();
    assert!(second.received().is_empty());
    assert_eq!(again, epub);
}

#[test]
fn failed_request_stops_and_a_rerun_sends_only_the_rest() {
    let dir = responses_dir("resumed");
    let failing = FakeTts::start(|i| match i {
        0 => Reply::Synthesize { step_ms: 500 },
        _ => Reply::Status(429),
    });
    let result = build_book(
        &source_zip(),
        &GoogleTts::with_endpoint(&failing.endpoint, API_KEY),
        &dir,
        MODIFIED,
    );
    assert!(
        matches!(&result, Err(Error::Synthesis { request, .. }) if request == REQUESTS[1]),
        "{result:?}"
    );
    assert_eq!(saved(&dir), [format!("{}.json", REQUESTS[0])]);

    let working = FakeTts::start(|_| Reply::Synthesize { step_ms: 500 });
    build_book(
        &source_zip(),
        &GoogleTts::with_endpoint(&working.endpoint, API_KEY),
        &dir,
        MODIFIED,
    )
    .unwrap();
    let requests = google_requests(&parse_aozora(SOURCE)).unwrap();
    let bodies: Vec<String> = working.received().into_iter().map(|r| r.body).collect();
    let rest: Vec<String> = requests[1..].iter().map(google_request_body).collect();
    assert_eq!(bodies, rest);
}

#[test]
fn unreadable_response_is_not_saved() {
    let dir = responses_dir("unreadable");
    let server = FakeTts::start(|_| Reply::Garbage);
    let result = build_book(
        &source_zip(),
        &GoogleTts::with_endpoint(&server.endpoint, API_KEY),
        &dir,
        MODIFIED,
    );
    assert!(
        matches!(&result, Err(Error::InvalidResponse { request, .. }) if request == REQUESTS[0]),
        "{result:?}"
    );
    assert!(saved(&dir).is_empty());
}
