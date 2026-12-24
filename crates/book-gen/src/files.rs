use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::Error;

/// 書きかけのファイルの名前に足す拡張子。
const PARTIAL_EXTENSION: &str = "part";

/// `NotFound` のほかの読み込みの失敗は `Error::Io` で返す。
pub(crate) fn read_if_exists(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(path, e)),
    }
}

/// 途中で止まっても、書きかけのファイルが `path` として残らないよう、別の名前に書いてから移す。
pub(crate) fn save(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut partial = OsString::from(path);
    partial.push(format!(".{PARTIAL_EXTENSION}"));
    let partial = PathBuf::from(partial);
    fs::write(&partial, bytes).map_err(|e| io_error(&partial, e))?;
    fs::rename(&partial, path).map_err(|e| io_error(path, e))
}

pub(crate) fn io_error(path: &Path, e: std::io::Error) -> Error {
    Error::Io(format!("{}：{e}", path.display()))
}
