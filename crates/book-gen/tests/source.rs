//! 統合テスト：青空文庫の本文の zip を、127.0.0.1 の偽のサーバーから取って本のフォルダに保存し、同じ URL なら保存したものを使い、別の URL なら止まることを確かめる。
//! zip として読めない本体を保存しないことと、保存した zip が読めなければ取り直すことも確かめる。

mod common;

use std::fs;
use std::path::PathBuf;

use book_gen::{fetch_source, Error, HttpClient};
use common::{zip_of, FakeSource};

/// テストごとの、まだない本のフォルダ。
fn book_dir(test: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("source")
        .join(test);
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn fetched_source_is_saved_and_reused_for_the_same_url() {
    let zip = zip_of("架空の本");
    let server = FakeSource::start(200, zip.clone());
    let dir = book_dir("reused");
    let client = HttpClient::direct();

    assert_eq!(fetch_source(&client, &server.url, &dir).unwrap(), zip);
    assert_eq!(fetch_source(&client, &server.url, &dir).unwrap(), zip);

    let received = server.received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].method, "GET");
    assert_eq!(received[0].path, "/cards/book.zip");
}

#[test]
fn a_different_url_for_the_same_book_stops_without_fetching() {
    let first = FakeSource::start(200, zip_of("架空の本"));
    let second = FakeSource::start(200, zip_of("別の架空の本"));
    let dir = book_dir("changed");
    let client = HttpClient::direct();
    fetch_source(&client, &first.url, &dir).unwrap();

    let result = fetch_source(&client, &second.url, &dir);

    assert_eq!(
        result,
        Err(Error::SourceUrlChanged {
            saved: first.url.clone(),
            requested: second.url.clone(),
        })
    );
    assert!(second.received().is_empty());
}

#[test]
fn failed_fetch_saves_nothing_and_a_rerun_fetches_again() {
    let missing = FakeSource::start(404, Vec::new());
    let dir = book_dir("failed");
    let client = HttpClient::direct();

    let result = fetch_source(&client, &missing.url, &dir);

    assert!(
        matches!(&result, Err(Error::Fetch { url, .. }) if *url == missing.url),
        "{result:?}"
    );
    let saved = fs::read_dir(&dir).map_or(0, |entries| entries.count());
    assert_eq!(saved, 0);
    fetch_source(&client, &missing.url, &dir).unwrap_err();
    assert_eq!(missing.received().len(), 2);
}

#[test]
fn body_unreadable_as_a_zip_is_not_saved_and_a_rerun_fetches_again() {
    let server = FakeSource::start(200, b"<html>not a zip</html>".to_vec());
    let dir = book_dir("not-a-zip");
    let client = HttpClient::direct();

    let result = fetch_source(&client, &server.url, &dir);

    assert!(matches!(&result, Err(Error::SourceZip(_))), "{result:?}");
    let saved = fs::read_dir(&dir).map_or(0, |entries| entries.count());
    assert_eq!(saved, 0);
    fetch_source(&client, &server.url, &dir).unwrap_err();
    assert_eq!(server.received().len(), 2);
}

#[test]
fn saved_zip_unreadable_as_a_zip_is_fetched_again() {
    let zip = zip_of("架空の本");
    let server = FakeSource::start(200, zip.clone());
    let dir = book_dir("broken-saved");
    let client = HttpClient::direct();
    fetch_source(&client, &server.url, &dir).unwrap();
    let saved_zip = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "zip"))
        .unwrap();
    fs::write(&saved_zip, b"<html>not a zip</html>").unwrap();

    assert_eq!(fetch_source(&client, &server.url, &dir).unwrap(), zip);
    assert_eq!(fs::read(&saved_zip).unwrap(), zip);
    assert_eq!(server.received().len(), 2);
}
