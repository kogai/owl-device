use std::fs;
use std::path::Path;
use std::time::Duration;

use ureq::Agent;

use crate::synthesize::{io_error, read_if_exists, save};
use crate::Error;

const SOURCE_FILE: &str = "source.zip";
/// 本のフォルダの、本文の zip を取った URL を書くファイル。
const SOURCE_URL_FILE: &str = "source.url";
const TIMEOUT: Duration = Duration::from_secs(300);

/// 外へ HTTP で頼む相手。本文の zip の取得と、合成の依頼に使う。
#[derive(Clone)]
pub struct HttpClient {
    pub(crate) agent: Agent,
}

impl HttpClient {
    /// 環境変数（`HTTPS_PROXY`・`NO_PROXY`）のプロキシを通して頼む。
    pub fn from_env() -> Self {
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
        HttpClient { agent }
    }

    /// プロキシを通さずに頼む。テストの偽のサーバーに向ける。
    pub fn direct() -> Self {
        let agent = Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        HttpClient { agent }
    }
}

/// 青空文庫の本文の zip を `url` から取って `book_dir` に保存し、その中身を返す。取った URL も `book_dir` に書く。
/// `book_dir` に同じ URL から取った zip があれば、取らずにそれを返す。
/// 別の URL から取った zip があれば、取らずに `Error::SourceUrlChanged` を返す。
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
            return Ok(zip);
        }
    }
    let zip = get(client, url)?;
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
