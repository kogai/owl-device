use std::io::{Cursor, Read};

use zip::ZipArchive;

use crate::Error;

/// 青空文庫のテキストから読んだ本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    /// 題名。テキストの 1 行目である。
    pub title: String,
    /// 著者。テキストの頭の、空行までの行の最後の行である。
    pub author: String,
    pub chapters: Vec<Chapter>,
    /// Unicode の符号位置が注記に書かれておらず、本文から落とした外字の数。
    pub dropped_gaiji: usize,
}

/// 本文の章。章の見出し（大見出しか中見出しの注記の付いた行か、全角の空白 3 つ以上で字下げした行）で始まる。
/// 本文の段落より前に見出しが続くときは、後の見出しを同じ章の中の見出しにする。
/// 最初の見出しより前に本文があれば、題名を見出しにした章にする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    /// 目次に出す見出し。
    pub title: String,
    /// 段落。見出しの段落を含む。
    pub paragraphs: Vec<Paragraph>,
}

impl Chapter {
    /// 章の文を、本文の順に返す。
    pub fn sentences(&self) -> impl Iterator<Item = &Sentence> {
        self.paragraphs.iter().flat_map(|p| p.sentences.iter())
    }
}

/// 本文の 1 行にあたる段落。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paragraph {
    pub kind: ParagraphKind,
    /// 段落の文。見出しは文に分けず、1 つの文にする。区切りは文を持たない。
    pub sentences: Vec<Sentence>,
}

/// 段落の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParagraphKind {
    Heading,
    Body,
    /// 「＊」や「○」だけの行による場面の区切り。読み上げない。
    Break,
}

/// 読み上げと強調の単位にする 1 つの文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence(pub Vec<Segment>);

impl Sentence {
    /// ルビを除いた文の文字列。
    pub fn plain(&self) -> String {
        self.0
            .iter()
            .map(|s| match s {
                Segment::Text(text) => text.as_str(),
                Segment::Ruby { base, .. } => base.as_str(),
            })
            .collect()
    }
}

/// 文の一続きの部分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// ルビのない文字列。
    Text(String),
    /// ルビの付いた文字列。
    Ruby {
        /// ルビを付ける文字列（親文字）。
        base: String,
        reading: String,
    },
}

/// 青空文庫の配る zip から、テキストのファイルを 1 つ取り出し、Shift_JIS から直して返す。
pub fn read_aozora_zip(bytes: &[u8]) -> Result<String, Error> {
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::SourceZip(e.to_string()))?;
    let names: Vec<String> = archive
        .file_names()
        .map(|n| n.map(|n| n.into_owned()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| Error::SourceZip(e.to_string()))?
        .into_iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".txt"))
        .collect();
    let [name] = names.as_slice() else {
        return Err(Error::SourceZip(format!(
            "テキストのファイルが 1 つでない：{names:?}"
        )));
    };
    let mut raw = Vec::new();
    archive
        .by_name(name)
        .and_then(|mut f| f.read_to_end(&mut raw).map_err(Into::into))
        .map_err(|e| Error::SourceZip(e.to_string()))?;
    let (text, _, had_errors) = encoding_rs::SHIFT_JIS.decode(&raw);
    if had_errors {
        return Err(Error::SourceZip(format!(
            "{name} を Shift_JIS として読めない"
        )));
    }
    Ok(text.into_owned())
}

/// 青空文庫の注記の始まりと終わり。
const NOTE_OPEN: &str = "［＃";
const NOTE_CLOSE: char = '］';
/// 外字の注記の前に置く記号。
const GAIJI_SYMBOL: char = '※';
/// 凡例の区切りの行の頭。
const LEGEND_RULE: &str = "-----";
/// 底本の情報の行の頭。ここから後は本文でない。
const COLOPHON: &str = "底本：";
/// 文の区切りにする文字。
const TERMINATORS: &[char] = &['。', '！', '？', '!', '?'];
/// 括弧の開きと閉じ。括弧の中では文を区切らない。
const OPENERS: &[char] = &['「', '『', '（', '(', '〔', '【', '〈'];
const CLOSERS: &[char] = &['」', '』', '）', ')', '〕', '】', '〉'];
/// 注記のない見出しの行の頭の字下げ。本文の段落の字下げ（全角の空白 1 つ）と見分ける。
const HEADING_INDENT: &str = "　　　";
/// この文字と空白だけの行を、場面の区切りにする。
const BREAK_MARKS: &[char] = &['＊', '*', '○', '◇', '◆', '□', '■', '☆', '★', '△', '▲'];

/// 青空文庫の注記付きのテキストを、章・段落・文に分ける。
/// 見出しの注記は「注記一覧　見出し」（https://www.aozora.gr.jp/annotation/heading.html）に、
/// ルビと `｜` は「注記一覧　その他」のルビの項（https://www.aozora.gr.jp/annotation/etc.html#ruby）に、
/// 外字の `U+XXXX` の注記とくの字点は「注記一覧　外字」（https://www.aozora.gr.jp/annotation/external_character.html）に、
/// `底本：` から後を本文としないことは「注記一覧　青空文庫を越えた利用から」（https://www.aozora.gr.jp/annotation/extra.html#end_annotation）に照らした。
/// ルビの項は、`｜` のないルビを、漢字のほか平仮名・片仮名・アルファベットのどれか一つの文字種だけの並びにも付けるとするが、ここでは漢字の並びにだけ付ける。
/// `［＃本文終わり］` の注記は扱わない。凡例の区切りの行、注記のない字下げの見出し、記号だけの区切りの行の扱いは、注記一覧と照らし合わせていない。
pub fn parse_aozora(text: &str) -> Book {
    let lines: Vec<&str> = text.lines().collect();
    let header_end = lines
        .iter()
        .position(|l| l.trim().is_empty())
        .unwrap_or(lines.len());
    let header = &lines[..header_end];
    let title = header.first().map_or("", |l| l.trim()).to_string();
    let author = match header {
        [_, .., last] => last.trim().to_string(),
        _ => String::new(),
    };
    let mut body = lines[header_end..]
        .iter()
        .skip_while(|l| l.trim().is_empty())
        .peekable();
    if body.peek().is_some_and(|l| l.starts_with(LEGEND_RULE)) {
        body.next();
        for line in body.by_ref() {
            if line.starts_with(LEGEND_RULE) {
                break;
            }
        }
    }

    let mut book = Book {
        title,
        author,
        chapters: Vec::new(),
        dropped_gaiji: 0,
    };
    for line in body.take_while(|l| !l.starts_with(COLOPHON)) {
        let mut level = line_level(line);
        if level == Level::Break {
            if book.chapters.is_empty() {
                book.chapters.push(Chapter {
                    title: book.title.clone(),
                    paragraphs: Vec::new(),
                });
            }
            let chapter = book.chapters.last_mut().expect("章は上で足した");
            chapter.paragraphs.push(Paragraph {
                kind: ParagraphKind::Break,
                sentences: Vec::new(),
            });
            continue;
        }
        let segments = segments(
            &line.replace("／″＼", "〴〵").replace("／＼", "〳〵"),
            &mut book.dropped_gaiji,
        );
        let sentences = if level == Level::Body {
            split_sentences(segments)
        } else {
            sentence(segments).into_iter().collect()
        };
        if sentences.is_empty() {
            continue;
        }
        let only_headings = book.chapters.last().is_some_and(|c| {
            c.paragraphs
                .iter()
                .all(|p| p.kind == ParagraphKind::Heading)
        });
        if level == Level::Chapter && only_headings {
            level = Level::Section;
        }
        if level == Level::Chapter {
            book.chapters.push(Chapter {
                title: sentences.iter().map(Sentence::plain).collect(),
                paragraphs: Vec::new(),
            });
        } else if book.chapters.is_empty() {
            book.chapters.push(Chapter {
                title: book.title.clone(),
                paragraphs: Vec::new(),
            });
        }
        let chapter = book.chapters.last_mut().expect("章は上で足した");
        chapter.paragraphs.push(Paragraph {
            kind: if level == Level::Body {
                ParagraphKind::Body
            } else {
                ParagraphKind::Heading
            },
            sentences,
        });
    }
    book
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Chapter,
    Section,
    Body,
    Break,
}

fn line_level(line: &str) -> Level {
    let notes: Vec<&str> = line
        .split(NOTE_OPEN)
        .skip(1)
        .filter_map(|rest| rest.split_once(NOTE_CLOSE).map(|(note, _)| note))
        .collect();
    if notes
        .iter()
        .any(|n| n.contains("大見出し") || n.contains("中見出し"))
    {
        Level::Chapter
    } else if notes.iter().any(|n| n.contains("小見出し")) {
        Level::Section
    } else if line.trim().chars().all(|c| BREAK_MARKS.contains(&c)) && !line.trim().is_empty() {
        Level::Break
    } else if line.starts_with(HEADING_INDENT) && notes.is_empty() && !line.contains(TERMINATORS) {
        Level::Chapter
    } else {
        Level::Body
    }
}

/// 1 行の注記を除き、外字を直し、ルビを分ける。
fn segments(line: &str, dropped_gaiji: &mut usize) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut text = String::new();
    let mut ruby_start: Option<usize> = None;
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let gaiji = c == GAIJI_SYMBOL && rest[c.len_utf8()..].starts_with(NOTE_OPEN);
        if gaiji || rest.starts_with(NOTE_OPEN) {
            let Some(end) = rest.find(NOTE_CLOSE) else {
                break;
            };
            if gaiji {
                match unicode_of_note(&rest[..end]) {
                    Some(ch) => text.push(ch),
                    None => *dropped_gaiji += 1,
                }
            }
            rest = &rest[end + NOTE_CLOSE.len_utf8()..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '｜' => ruby_start = Some(text.len()),
            '《' => {
                let (reading, after) = rest.split_once('》').unwrap_or((rest, ""));
                rest = after;
                let start = ruby_start.take().unwrap_or_else(|| kanji_run_start(&text));
                let base = text.split_off(start);
                if base.is_empty() {
                    continue;
                }
                if !text.is_empty() {
                    segments.push(Segment::Text(std::mem::take(&mut text)));
                }
                segments.push(Segment::Ruby {
                    base,
                    reading: reading.to_string(),
                });
            }
            _ => text.push(c),
        }
    }
    if !text.is_empty() {
        segments.push(Segment::Text(text));
    }
    segments
}

/// 外字の注記に書かれた `U+XXXX` の文字を返す。
fn unicode_of_note(note: &str) -> Option<char> {
    let (_, after) = note.split_once("U+")?;
    let hex: String = after
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    char::from_u32(u32::from_str_radix(&hex, 16).ok()?)
}

/// `text` の終わりに続く漢字の並びの始まりのバイトの位置。`｜` のないルビは、この並びに付く。
fn kanji_run_start(text: &str) -> usize {
    text.char_indices()
        .rev()
        .take_while(|(_, c)| is_kanji(*c))
        .last()
        .map_or(text.len(), |(i, _)| i)
}

fn is_kanji(c: char) -> bool {
    matches!(c,
        '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{3FFFF}'
        | '々' | '〆' | '〇' | 'ヶ')
}

/// 段落を文に分ける。文を終える文字のあとに続く閉じ括弧と文を終える文字は、その文に含める。
fn split_sentences(segments: Vec<Segment>) -> Vec<Sentence> {
    let mut sentences = Vec::new();
    let mut current = Vec::new();
    let mut text = String::new();
    let mut depth = 0usize;
    let mut ended = false;
    for segment in segments {
        match segment {
            Segment::Text(s) => {
                for c in s.chars() {
                    if ended && !TERMINATORS.contains(&c) && !CLOSERS.contains(&c) {
                        current.push(Segment::Text(std::mem::take(&mut text)));
                        sentences.extend(sentence(std::mem::take(&mut current)));
                        ended = false;
                    }
                    text.push(c);
                    if OPENERS.contains(&c) {
                        depth += 1;
                    } else if CLOSERS.contains(&c) {
                        depth = depth.saturating_sub(1);
                    } else if TERMINATORS.contains(&c) && depth == 0 {
                        ended = true;
                    }
                }
            }
            ruby => {
                if !text.is_empty() {
                    current.push(Segment::Text(std::mem::take(&mut text)));
                }
                if ended {
                    sentences.extend(sentence(std::mem::take(&mut current)));
                    ended = false;
                }
                current.push(ruby);
            }
        }
    }
    if !text.is_empty() {
        current.push(Segment::Text(text));
    }
    sentences.extend(sentence(current));
    sentences
}

/// 頭の空白を除いて文にする。空白しかなければ `None` を返す。
fn sentence(mut segments: Vec<Segment>) -> Option<Sentence> {
    if let Some(Segment::Text(first)) = segments.first_mut() {
        *first = first.trim_start().to_string();
        if first.is_empty() {
            segments.remove(0);
        }
    }
    let blank = segments.iter().all(|s| match s {
        Segment::Text(t) => t.trim().is_empty(),
        Segment::Ruby { .. } => false,
    });
    (!blank).then_some(Sentence(segments))
}
