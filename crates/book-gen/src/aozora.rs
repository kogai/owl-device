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

/// 本文の章。章の見出しで始まる。章の見出しは、大見出しか中見出しの注記の付いた行、
/// 行の頭にある、大見出しか中見出しの同行見出し・窓見出し、全角の空白 3 つ以上で字下げした行のどれかである。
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

/// 本文の 1 行にあたる段落。行の頭に同行見出しか窓見出しのある行は、見出しと本文の 2 つの段落にする。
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
/// `「X」は中見出し` のような、前の文字列 X に付ける注記で、X と注記の種類の間に置く文字列。
const NOTE_KIND_SEPARATOR: &str = "」は";
/// 開始／終了型の注記のうち、終わりの注記の種類の終わりに付く文字列。
const NOTE_END_SUFFIX: &str = "終わり";
/// 外字の注記の前に置く記号。
const GAIJI_SYMBOL: char = '※';
/// 凡例の区切りの行の頭。
const LEGEND_RULE: &str = "-----";
/// 底本の情報の行の頭。ここから後は本文でない。
const COLOPHON: &str = "底本：";
/// 底本の情報のないテキストで、本文の終わりを示す注記。
const END_OF_BODY: &str = "［＃本文終わり］";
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
/// `底本：` か `［＃本文終わり］` から後を本文としないことは「注記一覧　青空文庫を越えた利用から」（https://www.aozora.gr.jp/annotation/extra.html#end_annotation）に照らした。
/// 凡例の区切りの行、注記のない字下げの見出し、記号だけの区切りの行の扱いは、注記一覧と照らし合わせていない。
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
    for line in body.take_while(|l| !l.starts_with(COLOPHON) && !l.starts_with(END_OF_BODY)) {
        match run_in_heading(line) {
            Some((heading, level, rest)) => {
                push_paragraph(&mut book, heading, level);
                push_paragraph(&mut book, rest, Level::Body);
            }
            None => push_paragraph(&mut book, line, line_level(line)),
        }
    }
    book
}

/// 1 行を `level` の段落にして、本の終わりの章に足す。
fn push_paragraph(book: &mut Book, line: &str, mut level: Level) {
    if level == Level::Break {
        // 区切りは前後の段落の間を示すので、本文の前では捨てる。
        if let Some(chapter) = book.chapters.last_mut() {
            chapter.paragraphs.push(Paragraph {
                kind: ParagraphKind::Break,
                sentences: Vec::new(),
            });
        }
        return;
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
        return;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Chapter,
    Section,
    Body,
    Break,
}

fn line_level(line: &str) -> Level {
    let heading = notes(line)
        .map(|(_, _, note)| note_kind(note))
        .filter(|kind| !is_run_in(kind))
        .filter_map(heading_level)
        .min();
    if let Some(level) = heading {
        level
    } else if line.trim().chars().all(|c| BREAK_MARKS.contains(&c)) && !line.trim().is_empty() {
        Level::Break
    } else if line.starts_with(HEADING_INDENT)
        && notes(line).next().is_none()
        && !line.contains(TERMINATORS)
    {
        Level::Chapter
    } else {
        Level::Body
    }
}

/// 行の注記を、注記の始まりと終わりのバイトの位置と、`［＃` と `］` の間の文字列にして、行の順に返す。
fn notes(line: &str) -> impl Iterator<Item = (usize, usize, &str)> {
    line.match_indices(NOTE_OPEN).filter_map(move |(start, _)| {
        let inner = start + NOTE_OPEN.len();
        let len = line[inner..].find(NOTE_CLOSE)?;
        let end = inner + len + NOTE_CLOSE.len_utf8();
        Some((start, end, &line[inner..inner + len]))
    })
}

/// 注記の種類。`「X」は中見出し` のような、前の文字列 X に付ける注記では `NOTE_KIND_SEPARATOR` より後を返す。
fn note_kind(note: &str) -> &str {
    note.rsplit_once(NOTE_KIND_SEPARATOR)
        .map_or(note, |(_, kind)| kind)
}

/// 見出しの下に本文が同じ行で続く、同行見出しか窓見出しの注記の種類か。
fn is_run_in(kind: &str) -> bool {
    kind.starts_with("同行") || kind.starts_with("窓")
}

fn heading_level(kind: &str) -> Option<Level> {
    if kind.contains("大見出し") || kind.contains("中見出し") {
        Some(Level::Chapter)
    } else if kind.contains("小見出し") {
        Some(Level::Section)
    } else {
        None
    }
}

/// 行の頭にある同行見出しか窓見出しを、見出しの部分・見出しのレベル・行の残りに分けて返す。
/// 行の中ほどにある見出しは、章を分けると文の途中で章が変わるので、`None` を返して本文にする。
fn run_in_heading(line: &str) -> Option<(&str, Level, &str)> {
    let (start, end, note) = notes(line).find(|(_, _, note)| {
        let kind = note_kind(note);
        // 開始／終了型の注記では、終わりの注記で見出しの範囲が決まる。
        is_run_in(kind) && (kind != *note || kind.ends_with(NOTE_END_SUFFIX))
    })?;
    let level = heading_level(note_kind(note))?;
    let heading = &line[..end];
    let plain = |text: &str| Sentence(segments(text, &mut 0)).plain();
    let at_line_head = match note.rsplit_once(NOTE_KIND_SEPARATOR) {
        Some((target, _)) => plain(heading).trim() == target.strip_prefix('「')?,
        None => {
            let open = format!(
                "{NOTE_OPEN}{}{NOTE_CLOSE}",
                note.strip_suffix(NOTE_END_SUFFIX)?
            );
            plain(&line[..line[..start].rfind(&open)?])
                .trim()
                .is_empty()
        }
    };
    at_line_head.then_some((heading, level, &line[end..]))
}

/// 1 行の注記を除き、外字を直し、ルビを分ける。
/// 親文字が落とした外字を含むときに読みを捨てるのは、読みが外字の読みも含み、外字を除いた親文字に付けると、本文の文字と読みが食い違うからである。
/// 読みを外字の代わりに本文に入れないのは、親文字に外字より前の文字があると、その文字が本文と読みの両方で二度読まれるからである。
fn segments(line: &str, dropped_gaiji: &mut usize) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut text = String::new();
    let mut ruby_start: Option<usize> = None;
    let mut dropped_at: Option<usize> = None;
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
                    None => {
                        *dropped_gaiji += 1;
                        dropped_at = Some(text.len());
                    }
                }
            }
            rest = &rest[end + NOTE_CLOSE.len_utf8()..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '｜' => {
                ruby_start = Some(text.len());
                dropped_at = None;
            }
            '《' => {
                let (reading, after) = rest.split_once('》').unwrap_or((rest, ""));
                rest = after;
                let bar = ruby_start.take();
                let start = bar.unwrap_or_else(|| ruby_base_start(&text));
                // 外字の文字種はわからないので、すぐ後ろに漢字が続くときは、外字も漢字の並びの一部とみなす。
                let base_includes_dropped = dropped_at.is_some_and(|at| {
                    at > start
                        || at == start
                            && (bar.is_some()
                                || text[start..]
                                    .chars()
                                    .next()
                                    .is_some_and(|c| char_class(c) == Some(CharClass::Kanji)))
                });
                dropped_at = None;
                if base_includes_dropped {
                    // 捨てた親文字を本文に移すのは、後ろのルビの親文字が、捨てた親文字まで伸びないようにするためである。
                    push_text(&mut segments, std::mem::take(&mut text));
                    continue;
                }
                let base = text.split_off(start);
                if base.is_empty() {
                    continue;
                }
                push_text(&mut segments, std::mem::take(&mut text));
                segments.push(Segment::Ruby {
                    base,
                    reading: reading.to_string(),
                });
            }
            _ => text.push(c),
        }
    }
    push_text(&mut segments, text);
    segments
}

fn push_text(segments: &mut Vec<Segment>, text: String) {
    if text.is_empty() {
        return;
    }
    match segments.last_mut() {
        Some(Segment::Text(last)) => last.push_str(&text),
        _ => segments.push(Segment::Text(text)),
    }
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

/// `｜` のないルビが付く文字種。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Kanji,
    Hiragana,
    Katakana,
    Alphabet,
}

/// `text` の終わりに続く、同じ文字種の並びの始まりのバイトの位置。`｜` のないルビは、この並びに付く。
fn ruby_base_start(text: &str) -> usize {
    let mut chars = text.char_indices().rev();
    let Some((last, class)) = chars.next().and_then(|(i, c)| Some((i, char_class(c)?))) else {
        return text.len();
    };
    chars
        .take_while(|(_, c)| char_class(*c) == Some(class))
        .last()
        .map_or(last, |(i, _)| i)
}

/// 文字の文字種。注記一覧のルビの項のとおり、「仝々〆〇ヶ」を漢字にし、平仮名と片仮名を別の文字種にする。
/// アクセント付きの欧文の文字（U+00C0〜U+024F）をアルファベットにすることは、注記一覧に書かれておらず、推測である。
/// 長音符の「ー」を片仮名にすることは、注記一覧に書かれておらず、片仮名の語の中で使うことからの推測である。
fn char_class(c: char) -> Option<CharClass> {
    match c {
        '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{3FFFF}'
        | '々'
        | '〆'
        | '〇'
        | 'ヶ' => Some(CharClass::Kanji),
        '\u{3041}'..='\u{3096}' | 'ゝ' | 'ゞ' => Some(CharClass::Hiragana),
        '\u{30A1}'..='\u{30FA}' | 'ー' | 'ヽ' | 'ヾ' | '\u{31F0}'..='\u{31FF}' => {
            Some(CharClass::Katakana)
        }
        'A'..='Z' | 'a'..='z' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => Some(CharClass::Alphabet),
        '\u{00C0}'..='\u{024F}' if c != '×' && c != '÷' => Some(CharClass::Alphabet),
        _ => None,
    }
}

/// 段落を文に分ける。文を終える文字のあとに続く閉じ括弧と文を終える文字は、その文に含める。
/// 括弧の中では文を分けないが、段落の終わりまでに閉じない開き括弧があれば、括弧を数えずに分ける。
/// 何段落も続く会話では、閉じ括弧を最後の段落にだけ置く書き方があり、括弧を数えると段落の残りが 1 文になるからである。
fn split_sentences(segments: Vec<Segment>) -> Vec<Sentence> {
    let (sentences, unclosed) = split_at_terminators(segments.clone(), true);
    if unclosed {
        split_at_terminators(segments, false).0
    } else {
        sentences
    }
}

/// 段落を文を終える文字で分け、閉じていない開き括弧が残ったかとともに返す。
/// `count_brackets` のときは、括弧の中では文を分けない。
fn split_at_terminators(segments: Vec<Segment>, count_brackets: bool) -> (Vec<Sentence>, bool) {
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
                    } else if TERMINATORS.contains(&c) && (depth == 0 || !count_brackets) {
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
    (sentences, depth > 0)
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
