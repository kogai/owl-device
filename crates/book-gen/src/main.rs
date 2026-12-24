//! 青空文庫の本文の zip から、Google Cloud TTS で合成した音声と Media Overlays の付いた EPUB を作る。
//! `<本文の zip の URL> <本を置くフォルダ> <本の識別名>`：本を置くフォルダの下の `<本の識別名>` を本のフォルダとし、本文の zip を取って本のフォルダに保存し、
//! 本のフォルダの `responses` に応答のないリクエストだけ合成を頼んで応答を保存し、保存した応答から、本のフォルダに `<本の識別名>.epub` を書く。
//! API キーは環境変数 `GOOGLE_TTS_API_KEY` から読む。

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use book_gen::{build_book, fetch_source, GoogleTts, HttpClient};

const API_KEY_VARIABLE: &str = "GOOGLE_TTS_API_KEY";
/// `GOOGLE_TTS_API_KEY` がないときに送るダミーの値。Claude Code のクラウドのセッションの環境のプロキシが、本物のキーに差し替える前提で送る。
/// 差し替わるかは試していない。
const PROXY_INJECTED_KEY: &str = "injected-by-proxy";
const RESPONSES_DIR: &str = "responses";
const EPUB_EXTENSION: &str = "epub";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [url, books_dir, name] => build(url, Path::new(books_dir), name),
        _ => Err("使い方：<本文の zip の URL> <本を置くフォルダ> <本の識別名>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn build(url: &str, books_dir: &Path, name: &str) -> Result<(), String> {
    let book_dir = book_dir(books_dir, name)?;
    let epub = book_dir.join(format!("{name}.{EPUB_EXTENSION}"));
    let client = HttpClient::from_env();
    let source = fetch_source(&client, url, &book_dir).map_err(|e| e.to_string())?;
    let api_key = std::env::var(API_KEY_VARIABLE).unwrap_or_else(|_| PROXY_INJECTED_KEY.into());
    let tts = GoogleTts::new(&client, &api_key);
    let book = build_book(&source, &tts, &book_dir.join(RESPONSES_DIR), &utc_now())
        .map_err(|e| e.to_string())?;
    fs::write(&epub, book).map_err(|e| format!("{}：{e}", epub.display()))
}

/// `books_dir` の下の、識別名 `name` の本のフォルダ。本ごとのフォルダに閉じるよう、`name` が空・`.`・`..` のときと、区切りを含むときは拒む。
fn book_dir(books_dir: &Path, name: &str) -> Result<PathBuf, String> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(normal)), None) if normal == name => Ok(books_dir.join(name)),
        _ => Err(format!(
            "本の識別名 {name:?} は、空でなく、. と .. でなく、区切りを含まないものにする"
        )),
    }
}

/// いまの UTC の時刻を `CCYY-MM-DDThh:mm:ssZ` で返す。
/// 日付への直し方は、Howard Hinnant の「chrono-Compatible Low-Level Date Algorithms」の civil_from_days による。
fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_name_is_a_folder_under_the_books_folder() {
        assert_eq!(
            book_dir(Path::new("books"), "a-book"),
            Ok(Path::new("books").join("a-book"))
        );
    }

    #[test]
    fn empty_dot_parent_and_names_with_separators_are_rejected() {
        for name in ["", ".", "..", "a/b", "a/", "a/.", "/a", "./a"] {
            assert!(book_dir(Path::new("books"), name).is_err(), "{name:?}");
        }
    }
}
