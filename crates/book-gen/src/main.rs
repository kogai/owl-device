//! 青空文庫の zip から、Google Cloud TTS で合成した音声と Media Overlays の付いた EPUB を作る。
//! `<zip> <応答のフォルダ> <EPUB>`：応答のフォルダにないリクエストだけ合成を頼んで応答を保存し、保存した応答から EPUB を書く。
//! API キーは環境変数 `GOOGLE_TTS_API_KEY` から読む。

use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use book_gen::{build_book, GoogleTts};

const API_KEY_VARIABLE: &str = "GOOGLE_TTS_API_KEY";
/// `GOOGLE_TTS_API_KEY` がないときに送る値。キーは、この環境のプロキシがヘッダに差し込む。
const PROXY_INJECTED_KEY: &str = "injected-by-proxy";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [source, responses, epub] => build(source, responses, epub),
        _ => Err("使い方：<zip> <応答のフォルダ> <EPUB>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn build(source: &str, responses: &str, epub: &str) -> Result<(), String> {
    let bytes = fs::read(source).map_err(|e| format!("{source}：{e}"))?;
    let api_key = std::env::var(API_KEY_VARIABLE).unwrap_or_else(|_| PROXY_INJECTED_KEY.into());
    let tts = GoogleTts::new(&api_key);
    let book =
        build_book(&bytes, &tts, Path::new(responses), &utc_now()).map_err(|e| e.to_string())?;
    fs::write(epub, book).map_err(|e| format!("{epub}：{e}"))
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
