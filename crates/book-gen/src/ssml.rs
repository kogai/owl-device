use crate::aozora::{Book, Segment, Sentence};
use crate::{chapter_name, escape, sentence_id, Error};

/// 最後の文の終わりの時刻を取るために、SSML の終わりに置く `<mark>` の名前。文の id と重ならない。
pub const END_MARK: &str = "end";

/// 合成のサービスに送る 1 つのリクエスト。音声のファイル 1 つにあたる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynthesisRequest {
    /// リクエストの名前。合成の結果のファイルと音声のファイルの名前の、拡張子を除いた部分にする。
    pub name: String,
    /// 章の番号（0 から）。
    pub chapter: usize,
    /// このリクエストで読む文の id。本文の順に並ぶ。
    pub sentence_ids: Vec<String>,
    /// 送る SSML。文ごとの `<mark>` と、終わりの `END_MARK` の `<mark>` を含む。
    pub ssml: String,
}

/// サービスごとの SSML の書き方と、1 つのリクエストの上限。
pub(crate) struct Dialect {
    /// 文より前に置く SSML（`<speak>` など）。
    pub open: String,
    /// 終わりの `<mark>` より後に置く SSML（`</speak>` など）。
    pub close: String,
    /// 名前から `<mark>` にあたる要素を作る。
    pub mark: fn(&str) -> String,
    /// SSML の全体のバイト数の上限。
    pub max_bytes: usize,
    /// 読み上げる文字（ルビの付いた文字は読み方）の数の上限。
    pub max_spoken_chars: usize,
}

/// 本を、章をまたがないリクエストに分ける。各リクエストが `dialect` の上限に収まるよう、文の切れ目で分ける。
/// 1 つの文だけで上限を超えるときは `Error::SentenceTooLong` を返す。
pub(crate) fn pack(book: &Book, dialect: &Dialect) -> Result<Vec<SynthesisRequest>, Error> {
    let tail = (dialect.mark)(END_MARK) + &dialect.close;
    let budget = dialect.max_bytes - dialect.open.len() - tail.len();
    let mut requests = Vec::new();
    for (chapter, c) in book.chapters.iter().enumerate() {
        let first = requests.len();
        let mut ids = Vec::new();
        let mut body = String::new();
        let mut spoken = 0;
        for (index, sentence) in c.sentences().enumerate() {
            let id = sentence_id(index);
            let part = (dialect.mark)(&id) + "<s>" + &sentence_ssml(sentence) + "</s>";
            let chars = spoken_chars(sentence);
            if part.len() > budget || chars > dialect.max_spoken_chars {
                return Err(Error::SentenceTooLong {
                    chapter: chapter_name(chapter),
                    sentence: id,
                });
            }
            if body.len() + part.len() > budget || spoken + chars > dialect.max_spoken_chars {
                let index = requests.len() - first;
                requests.push(request(chapter, index, &mut ids, &mut body, dialect, &tail));
                spoken = 0;
            }
            ids.push(id);
            body.push_str(&part);
            spoken += chars;
        }
        if !ids.is_empty() {
            let index = requests.len() - first;
            requests.push(request(chapter, index, &mut ids, &mut body, dialect, &tail));
        }
    }
    Ok(requests)
}

fn request(
    chapter: usize,
    index: usize,
    ids: &mut Vec<String>,
    body: &mut String,
    dialect: &Dialect,
    tail: &str,
) -> SynthesisRequest {
    SynthesisRequest {
        name: format!("{}-{:03}", chapter_name(chapter), index + 1),
        chapter,
        sentence_ids: std::mem::take(ids),
        ssml: format!("{}{}{tail}", dialect.open, std::mem::take(body)),
    }
}

fn spoken_chars(sentence: &Sentence) -> usize {
    sentence
        .0
        .iter()
        .map(|s| match s {
            Segment::Text(text) => text.chars().count(),
            Segment::Ruby { reading, .. } => reading.chars().count(),
        })
        .sum()
}

/// 文を SSML にする。ルビは、読み方として `<sub>` の `alias` に渡す。
fn sentence_ssml(sentence: &Sentence) -> String {
    sentence
        .0
        .iter()
        .map(|s| match s {
            Segment::Text(text) => escape(text),
            Segment::Ruby { base, reading } => {
                format!("<sub alias=\"{}\">{}</sub>", escape(reading), escape(base))
            }
        })
        .collect()
}
