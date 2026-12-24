use std::fs;
use std::path::Path;

use crate::aozora::read_aozora_zip;
use crate::files::{io_error, read_if_exists, save};
use crate::http::HttpClient;
use crate::Error;

const SOURCE_FILE: &str = "source.zip";
/// 本のフォルダの、本文の zip を取った URL を書くファイル。
const SOURCE_URL_FILE: &str = "source.url";
/// 青空文庫の本文の zip を `url` から取って `book_dir` に保存し、その中身を返す。取った URL も `book_dir` に書く。
/// `book_dir` に同じ URL から取った zip があり、青空文庫の zip として読めれば、取らずにそれを返す。読めなければ取り直す。
/// 別の URL から取った zip があれば、取らずに `Error::SourceUrlChanged` を返す。
/// 取った本体が青空文庫の zip として読めなければ、保存せずに `Error::SourceZip` を返す。
pub fn fetch_source(client: &HttpClient, url: &str, book_dir: &Path) -> Result<Vec<u8>, Error> {
    let zip_path = book_dir.join(SOURCE_FILE);
    let url_path = book_dir.join(SOURCE_URL_FILE);
    if let Some(saved) = read_if_exists(&url_path)? {
        let saved = String::from_utf8_lossy(&saved).into_owned();
        if saved != url {
            return Err(Error::SourceUrlChanged {
                saved,
                requested: url.into(),
            });
        }
        if let Some(zip) = read_if_exists(&zip_path)? {
            if read_aozora_zip(&zip).is_ok() {
                return Ok(zip);
            }
        }
    }
    let zip = get(client, url)?;
    read_aozora_zip(&zip)?;
    fs::create_dir_all(book_dir).map_err(|e| io_error(book_dir, e))?;
    save(&zip_path, &zip)?;
    save(&url_path, url.as_bytes())?;
    Ok(zip)
}

fn get(client: &HttpClient, url: &str) -> Result<Vec<u8>, Error> {
    let failed = |reason: String| Error::Fetch {
        url: url.into(),
        reason,
    };
    let mut response = client
        .agent
        .get(url)
        .call()
        .map_err(|e| failed(e.to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(failed(status.to_string()));
    }
    response
        .body_mut()
        .read_to_vec()
        .map_err(|e| failed(e.to_string()))
}
