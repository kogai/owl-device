//! 統合テスト：青空文庫の書式の架空の本のテキストを章と文に分け、合成のリクエストを作り、合成の結果をまねた応答から EPUB を作る。
//! 作った EPUB の SMIL の区間が応答の時刻どおりであることと、OPF・nav・XHTML の中身を確かめる。

mod common;

use std::collections::HashMap;
use std::io::{Cursor, Write};

use book_gen::{
    build_epub, google_request_body, google_requests, parse_aozora, parse_google_response,
    read_aozora_zip, Book, Chapter, Error, Paragraph, ParagraphKind, Segment, Sentence, Synthesis,
    SynthesisRequest, END_MARK, GOOGLE_SSML_MAX_BYTES,
};
use common::{entry, entry_bytes, fake_response, marks, open_epub, smil_pars, Par};
use serde_json::{json, Value};
use zip::CompressionMethod;

const SOURCE: &str = "\
架空の本
架空の著者

-------------------------------------------------------
【テキスト中に現れる記号について】

《》：ルビ
-------------------------------------------------------

　僕は港の灯台守である。僕は猫を飼っている。
［＃３字下げ］第一章［＃「第一章」は大見出し］
　｜灯台《とうだい》に登る。猫は「もう帰ろう。」と鳴いた。それから※［＃「sparkles」、U+2728、1-2-3］と※［＃「てへん＋劣」、第4水準2-13-28］。
［＃５字下げ］＊［＃「＊」は小見出し］
　海の上で星座《せいざ》を数える。A&Bの船が来た！
［＃３字下げ］第二章［＃「第二章」は大見出し］

　短い。
底本：「架空の本」架空の文庫
";

fn text(s: &str) -> Segment {
    Segment::Text(s.into())
}

fn ruby(base: &str, reading: &str) -> Segment {
    Segment::Ruby {
        base: base.into(),
        reading: reading.into(),
    }
}

#[test]
fn source_splits_into_chapters_paragraphs_and_sentences() {
    let book = parse_aozora(SOURCE);
    assert_eq!(book.title, "架空の本");
    assert_eq!(book.author, "架空の著者");
    assert_eq!(book.dropped_gaiji, 1);
    let titles: Vec<&str> = book.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["架空の本", "第一章", "第二章"]);
    let first: Vec<String> = book.chapters[0].sentences().map(Sentence::plain).collect();
    assert_eq!(first, ["僕は港の灯台守である。", "僕は猫を飼っている。"]);
    let part_one: Vec<&Sentence> = book.chapters[1].sentences().collect();
    assert_eq!(
        part_one.iter().map(|s| s.plain()).collect::<Vec<_>>(),
        [
            "第一章",
            "灯台に登る。",
            "猫は「もう帰ろう。」と鳴いた。",
            "それから\u{2728}と。",
            "＊",
            "海の上で星座を数える。",
            "A&Bの船が来た！",
        ]
    );
    assert_eq!(part_one[1].0, [ruby("灯台", "とうだい"), text("に登る。")]);
    assert_eq!(
        part_one[5].0,
        [text("海の上で"), ruby("星座", "せいざ"), text("を数える。")]
    );
    let kinds: Vec<ParagraphKind> = book.chapters[1].paragraphs.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [
            ParagraphKind::Heading,
            ParagraphKind::Body,
            ParagraphKind::Heading,
            ParagraphKind::Body,
        ]
    );
    let last: Vec<String> = book.chapters[2].sentences().map(Sentence::plain).collect();
    assert_eq!(last, ["第二章", "短い。"]);
}

/// 見出しを注記でなく全角の空白の字下げで書き、場面を「＊」と「○」だけの行で区切ったテキスト。青空文庫には、この書き方のテキストもある。
const INDENTED_SOURCE: &str = "\
字下げの本
架空の著者

　　　　　第一章

［＃改ページ］

　　　　　前置き

　僕は南の島で笛を習った。

　　　　　　　　＊

（三月一日）
　朝、パンを焼く。
　　　　　第二章

　　　○

おしまい！
底本：「字下げの本」架空の文庫
";

#[test]
fn indented_lines_head_chapters_and_mark_only_lines_break_scenes() {
    let book = parse_aozora(INDENTED_SOURCE);
    let titles: Vec<&str> = book.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["第一章", "第二章"]);
    let part_one = &book.chapters[0];
    let kinds: Vec<ParagraphKind> = part_one.paragraphs.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [
            ParagraphKind::Heading,
            ParagraphKind::Heading,
            ParagraphKind::Body,
            ParagraphKind::Break,
            ParagraphKind::Body,
            ParagraphKind::Body,
        ]
    );
    let sentences: Vec<String> = part_one.sentences().map(Sentence::plain).collect();
    assert_eq!(
        sentences,
        [
            "第一章",
            "前置き",
            "僕は南の島で笛を習った。",
            "（三月一日）",
            "朝、パンを焼く。",
        ]
    );
    let part_two: Vec<String> = book.chapters[1].sentences().map(Sentence::plain).collect();
    assert_eq!(part_two, ["第二章", "おしまい！"]);

    let (_, bytes) = epub_with_fake_responses(&book);
    let mut epub = open_epub(bytes);
    let xhtml = entry(&mut epub, "EPUB/chapter-001.xhtml");
    let doc = xhtml_document(&xhtml);
    assert_eq!(
        doc.descendants().filter(|n| n.has_tag_name("hr")).count(),
        1
    );
    assert_eq!(
        smil_pars(&entry(&mut epub, "EPUB/chapter-001.smil")).len(),
        5
    );
}

#[test]
fn text_file_in_aozora_zip_is_read_as_shift_jis() {
    let (encoded, _, _) = encoding_rs::SHIFT_JIS.encode(SOURCE);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("book.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&encoded).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert_eq!(read_aozora_zip(&bytes).unwrap(), SOURCE);
}

#[test]
fn each_request_marks_every_sentence_and_reads_ruby_as_alias() {
    let book = parse_aozora(SOURCE);
    let requests = google_requests(&book).unwrap();
    let names: Vec<&str> = requests.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        ["chapter-001-001", "chapter-002-001", "chapter-003-001"]
    );
    let second = &requests[1];
    assert_eq!(
        second.sentence_ids,
        ["s1", "s2", "s3", "s4", "s5", "s6", "s7"]
    );
    assert_eq!(
        marks(&second.ssml),
        ["s1", "s2", "s3", "s4", "s5", "s6", "s7", END_MARK]
    );
    assert!(second
        .ssml
        .contains("<s><sub alias=\"とうだい\">灯台</sub>に登る。</s>"));
    assert!(second.ssml.contains("A&amp;Bの船"));
    roxmltree::Document::parse(&second.ssml).unwrap();

    let body: Value = serde_json::from_str(&google_request_body(second)).unwrap();
    assert_eq!(body["input"]["ssml"], second.ssml.as_str());
    assert_eq!(body["enableTimePointing"], json!(["SSML_MARK"]));
    assert_eq!(body["audioConfig"]["audioEncoding"], "MP3");
    assert_eq!(body["voice"]["languageCode"], "ja-JP");
}

/// 「あ」を `chars` 個並べた 1 文の段落を、`count` 個並べた本のテキスト。
fn long_book(count: usize, chars: usize) -> String {
    let line = format!("　{}。\n", "あ".repeat(chars));
    format!("題\n著者\n\n{}", line.repeat(count))
}

#[test]
fn long_chapter_is_split_into_requests_within_the_limit_at_sentence_boundaries() {
    let book = parse_aozora(&long_book(10, 400));
    let requests = google_requests(&book).unwrap();
    assert!(requests.len() > 1);
    let mut ids = Vec::new();
    for request in &requests {
        assert!(
            request.ssml.len() <= GOOGLE_SSML_MAX_BYTES,
            "{}",
            request.name
        );
        ids.extend(request.sentence_ids.iter().cloned());
    }
    let expected: Vec<String> = (1..=10).map(|i| format!("s{i}")).collect();
    assert_eq!(ids, expected);
    assert_eq!(requests[1].name, "chapter-001-002");
}

#[test]
fn sentence_beyond_the_limit_alone_is_an_error() {
    let book = parse_aozora(&long_book(1, GOOGLE_SSML_MAX_BYTES / 3));
    assert_eq!(
        google_requests(&book),
        Err(Error::SentenceTooLong {
            chapter: "chapter-001".into(),
            sentence: "s1".into(),
        })
    );
}

/// 応答の JSON を、Google Cloud TTS の応答として読む。
fn syntheses(responses: &HashMap<String, String>) -> HashMap<String, Synthesis> {
    responses
        .iter()
        .map(|(name, text)| (name.clone(), parse_google_response(name, text).unwrap()))
        .collect()
}

fn epub_with_fake_responses(book: &Book) -> (Vec<SynthesisRequest>, Vec<u8>) {
    let requests = google_requests(book).unwrap();
    let responses: HashMap<String, String> = requests
        .iter()
        .map(|r| {
            (
                r.name.clone(),
                fake_response(&r.ssml, r.name.as_bytes(), 1_250),
            )
        })
        .collect();
    let epub = build_epub(
        book,
        &requests,
        &syntheses(&responses),
        "2026-12-14T00:00:00Z",
    )
    .unwrap();
    (requests, epub)
}

/// XHTML は `<!DOCTYPE html>` を持つので、DTD を許して読む。
fn xhtml_document(text: &str) -> roxmltree::Document<'_> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    roxmltree::Document::parse_with_options(text, options).unwrap()
}

#[test]
fn epub_smil_clips_follow_the_timepoints_and_point_at_sentences() {
    let book = parse_aozora(SOURCE);
    let (requests, bytes) = epub_with_fake_responses(&book);
    let mut epub = open_epub(bytes);

    let mimetype = epub.by_index(0).unwrap();
    assert_eq!(mimetype.name().unwrap(), "mimetype");
    assert_eq!(mimetype.compression(), CompressionMethod::Stored);
    drop(mimetype);
    assert_eq!(entry(&mut epub, "mimetype"), "application/epub+zip");

    let pars = smil_pars(&entry(&mut epub, "EPUB/chapter-002.smil"));
    let clock = |ms: u32| format!("0:00:{:02}.{:03}", ms / 1000, ms % 1000);
    let expected: Vec<Par> = (0..7)
        .map(|i| Par {
            text: format!("chapter-002.xhtml#s{}", i + 1),
            audio: "chapter-002-001.mp3".into(),
            begin: clock(i * 1_250),
            end: clock((i + 1) * 1_250),
        })
        .collect();
    assert_eq!(pars, expected);
    assert_eq!(
        entry_bytes(&mut epub, "EPUB/chapter-002-001.mp3"),
        requests[1].name.as_bytes()
    );

    let xhtml = entry(&mut epub, "EPUB/chapter-002.xhtml");
    let doc = xhtml_document(&xhtml);
    for par in &pars {
        let id = par.text.strip_prefix("chapter-002.xhtml#").unwrap();
        let node = doc
            .descendants()
            .find(|n| n.attribute("id") == Some(id))
            .unwrap_or_else(|| panic!("{id}"));
        assert!(node.text().is_some() || node.has_children());
    }
    let second = doc
        .descendants()
        .find(|n| n.attribute("id") == Some("s2"))
        .unwrap();
    let ruby = second.children().find(|n| n.has_tag_name("ruby")).unwrap();
    assert_eq!(ruby.text(), Some("灯台"));
}

#[test]
fn package_declares_overlays_durations_and_table_of_contents() {
    let book = parse_aozora(SOURCE);
    let (_, bytes) = epub_with_fake_responses(&book);
    let mut epub = open_epub(bytes);

    let container = entry(&mut epub, "META-INF/container.xml");
    assert!(container.contains("full-path=\"EPUB/package.opf\""));
    let opf = entry(&mut epub, "EPUB/package.opf");
    let doc = roxmltree::Document::parse(&opf).unwrap();
    let durations: Vec<(Option<&str>, &str)> = doc
        .descendants()
        .filter(|n| n.attribute("property") == Some("media:duration"))
        .map(|n| (n.attribute("refines"), n.text().unwrap()))
        .collect();
    // 章の文の数は 2・7・2 で、文 1 つの区間は 1.25 秒である。
    assert_eq!(
        durations,
        [
            (None, "0:00:13.750"),
            (Some("#chapter-001-smil"), "0:00:02.500"),
            (Some("#chapter-002-smil"), "0:00:08.750"),
            (Some("#chapter-003-smil"), "0:00:02.500"),
        ]
    );
    let chapter = doc
        .descendants()
        .find(|n| n.attribute("id") == Some("chapter-002"))
        .unwrap();
    assert_eq!(chapter.attribute("href"), Some("chapter-002.xhtml"));
    assert_eq!(chapter.attribute("media-overlay"), Some("chapter-002-smil"));
    let spine: Vec<&str> = doc
        .descendants()
        .filter(|n| n.has_tag_name("itemref"))
        .map(|n| n.attribute("idref").unwrap())
        .collect();
    assert_eq!(spine, ["chapter-001", "chapter-002", "chapter-003"]);
    for item in doc.descendants().filter(|n| n.has_tag_name("item")) {
        let href = item.attribute("href").unwrap();
        assert!(
            epub.index_for_name(&format!("EPUB/{href}")).is_some(),
            "{href}"
        );
    }

    let nav = entry(&mut epub, "EPUB/nav.xhtml");
    let nav = xhtml_document(&nav);
    let links: Vec<(&str, &str)> = nav
        .descendants()
        .filter(|n| n.has_tag_name("a"))
        .map(|n| (n.attribute("href").unwrap(), n.text().unwrap()))
        .collect();
    assert_eq!(
        links,
        [
            ("chapter-001.xhtml", "架空の本"),
            ("chapter-002.xhtml", "第一章"),
            ("chapter-003.xhtml", "第二章"),
        ]
    );
}

#[test]
fn missing_response_or_mark_is_an_error() {
    let book = parse_aozora(SOURCE);
    let requests = google_requests(&book).unwrap();
    let mut responses: HashMap<String, String> = requests
        .iter()
        .map(|r| (r.name.clone(), fake_response(&r.ssml, b"mp3", 1_000)))
        .collect();
    let modified = "2026-12-14T00:00:00Z";

    let mut without_mark: Value = serde_json::from_str(&responses["chapter-002-001"]).unwrap();
    without_mark["timepoints"].as_array_mut().unwrap().pop();
    responses.insert("chapter-002-001".into(), without_mark.to_string());
    assert_eq!(
        build_epub(&book, &requests, &syntheses(&responses), modified),
        Err(Error::MissingMark {
            request: "chapter-002-001".into(),
            mark: END_MARK.into(),
        })
    );

    responses.remove("chapter-002-001");
    assert_eq!(
        build_epub(&book, &requests, &syntheses(&responses), modified),
        Err(Error::MissingResponse("chapter-002-001".into()))
    );
}

#[test]
fn google_response_without_audio_is_invalid() {
    let text = json!({ "timepoints": [] }).to_string();
    assert!(matches!(
        parse_google_response("chapter-001-001", &text),
        Err(Error::InvalidResponse { request, .. }) if request == "chapter-001-001"
    ));
}

#[test]
fn break_before_the_first_chapter_is_dropped() {
    let book = parse_aozora(
        "題\n著\n\n＊＊＊\n［＃大見出し］第一章［＃大見出し終わり］\n　本文である。\n",
    );
    let titles: Vec<&str> = book.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["第一章"]);
    let kinds: Vec<ParagraphKind> = book.chapters[0].paragraphs.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [ParagraphKind::Heading, ParagraphKind::Body]);
}

#[test]
fn chapter_without_sentences_is_left_out_of_the_epub() {
    let mut book = parse_aozora(SOURCE);
    book.chapters.insert(
        1,
        Chapter {
            title: "空の章".into(),
            paragraphs: vec![Paragraph {
                kind: ParagraphKind::Break,
                sentences: Vec::new(),
            }],
        },
    );
    let (_, bytes) = epub_with_fake_responses(&book);
    let mut epub = open_epub(bytes);
    assert!(epub.index_for_name("EPUB/chapter-002.xhtml").is_none());
    assert!(epub.index_for_name("EPUB/chapter-002.smil").is_none());

    let opf = entry(&mut epub, "EPUB/package.opf");
    let doc = roxmltree::Document::parse(&opf).unwrap();
    let spine: Vec<&str> = doc
        .descendants()
        .filter(|n| n.has_tag_name("itemref"))
        .map(|n| n.attribute("idref").unwrap())
        .collect();
    assert_eq!(spine, ["chapter-001", "chapter-003", "chapter-004"]);
    assert!(!opf.contains("chapter-002"));

    let nav = entry(&mut epub, "EPUB/nav.xhtml");
    let nav = xhtml_document(&nav);
    let links: Vec<&str> = nav
        .descendants()
        .filter(|n| n.has_tag_name("a"))
        .map(|n| n.attribute("href").unwrap())
        .collect();
    assert_eq!(
        links,
        [
            "chapter-001.xhtml",
            "chapter-003.xhtml",
            "chapter-004.xhtml"
        ]
    );
}

/// 見出しのあとに同じ行で本文が続く、同行見出しと窓見出しの注記を持つテキスト。
const RUN_IN_HEADING_SOURCE: &str = "\
題
著

［＃大見出し］一［＃大見出し終わり］
　前の文である。
二［＃「二」は同行中見出し］　海へ行った。山へ行った。
［＃１字下げ］浜辺《はまべ》［＃「浜辺」は窓小見出し］　波を見た。
［＃同行中見出し］三［＃同行中見出し終わり］　雨だ。
　港に着く。岬［＃「岬」は窓中見出し］　を見た。
";

#[test]
fn run_in_heading_heads_only_its_target_and_the_rest_of_the_line_is_body() {
    let book = parse_aozora(RUN_IN_HEADING_SOURCE);
    let titles: Vec<&str> = book.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["一", "二", "三"]);

    let paragraphs = |chapter: usize| -> Vec<(ParagraphKind, Vec<String>)> {
        book.chapters[chapter]
            .paragraphs
            .iter()
            .map(|p| (p.kind, p.sentences.iter().map(Sentence::plain).collect()))
            .collect()
    };
    let strings = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        paragraphs(1),
        [
            (ParagraphKind::Heading, strings(&["二"])),
            (
                ParagraphKind::Body,
                strings(&["海へ行った。", "山へ行った。"])
            ),
            (ParagraphKind::Heading, strings(&["浜辺"])),
            (ParagraphKind::Body, strings(&["波を見た。"])),
        ]
    );
    assert_eq!(
        book.chapters[1].paragraphs[2].sentences[0].0,
        [ruby("浜辺", "はまべ")]
    );
    assert_eq!(
        paragraphs(2),
        [
            (ParagraphKind::Heading, strings(&["三"])),
            (ParagraphKind::Body, strings(&["雨だ。"])),
            (
                ParagraphKind::Body,
                strings(&["港に着く。", "岬　を見た。"])
            ),
        ]
    );
}

#[test]
fn paragraph_with_an_unclosed_bracket_is_split_without_counting_brackets() {
    let book = parse_aozora(
        "題\n著\n\n　「一つ目の文である。二つ目の文である。\n　「三つ目。四つ目。」\n",
    );
    let paragraphs: Vec<Vec<String>> = book.chapters[0]
        .paragraphs
        .iter()
        .map(|p| p.sentences.iter().map(Sentence::plain).collect())
        .collect();
    assert_eq!(
        paragraphs,
        [
            vec!["「一つ目の文である。", "二つ目の文である。"],
            vec!["「三つ目。四つ目。」"],
        ]
    );
}

#[test]
fn ruby_without_bar_covers_the_run_of_one_character_class_before_it() {
    let book = parse_aozora(
        "題\n著\n\n　僕はコーヒー《珈琲》とWiki《ウィキ》とＡＢ《エービー》を書いた。\n　空は、もや《靄》に包まれた市ヶ谷《いちがや》だった。\n",
    );
    let sentences: Vec<&Sentence> = book.chapters[0].sentences().collect();
    assert_eq!(
        sentences[0].0,
        [
            text("僕は"),
            ruby("コーヒー", "珈琲"),
            text("と"),
            ruby("Wiki", "ウィキ"),
            text("と"),
            ruby("ＡＢ", "エービー"),
            text("を書いた。"),
        ]
    );
    assert_eq!(
        sentences[1].0,
        [
            text("空は、"),
            ruby("もや", "靄"),
            text("に包まれた"),
            ruby("市ヶ谷", "いちがや"),
            text("だった。"),
        ]
    );
}

#[test]
fn text_after_the_end_of_body_note_is_not_body() {
    let book = parse_aozora("題\n著\n\n　本文である。\n［＃本文終わり］\n　記載事項である。\n");
    let sentences: Vec<String> = book
        .chapters
        .iter()
        .flat_map(|c| c.sentences().map(Sentence::plain))
        .collect();
    assert_eq!(sentences, ["本文である。"]);
}

/// `request` の応答の、`mark` の timepoint の時刻を `seconds` にする。
fn set_mark_time(responses: &mut HashMap<String, String>, request: &str, mark: &str, seconds: f64) {
    let mut json: Value = serde_json::from_str(&responses[request]).unwrap();
    for point in json["timepoints"].as_array_mut().unwrap() {
        if point["markName"] == mark {
            point["timeSeconds"] = json!(seconds);
        }
    }
    responses.insert(request.into(), json.to_string());
}

#[test]
fn zero_length_clip_has_no_par_but_its_sentence_stays_in_the_xhtml() {
    let book = parse_aozora(SOURCE);
    let requests = google_requests(&book).unwrap();
    let mut responses: HashMap<String, String> = requests
        .iter()
        .map(|r| (r.name.clone(), fake_response(&r.ssml, b"mp3", 1_000)))
        .collect();
    set_mark_time(&mut responses, "chapter-002-001", "s3", 3.0);
    let bytes = build_epub(
        &book,
        &requests,
        &syntheses(&responses),
        "2026-12-14T00:00:00Z",
    )
    .unwrap();
    let mut epub = open_epub(bytes);
    let texts: Vec<String> = smil_pars(&entry(&mut epub, "EPUB/chapter-002.smil"))
        .into_iter()
        .map(|p| p.text)
        .collect();
    let expected: Vec<String> = [1, 2, 4, 5, 6, 7]
        .iter()
        .map(|i| format!("chapter-002.xhtml#s{i}"))
        .collect();
    assert_eq!(texts, expected);
    let xhtml = entry(&mut epub, "EPUB/chapter-002.xhtml");
    let doc = xhtml_document(&xhtml);
    assert!(doc.descendants().any(|n| n.attribute("id") == Some("s3")));
}

#[test]
fn clip_ending_before_it_begins_is_an_error() {
    let book = parse_aozora(SOURCE);
    let requests = google_requests(&book).unwrap();
    let mut responses: HashMap<String, String> = requests
        .iter()
        .map(|r| (r.name.clone(), fake_response(&r.ssml, b"mp3", 1_000)))
        .collect();
    set_mark_time(&mut responses, "chapter-002-001", "s3", 3.5);
    assert_eq!(
        build_epub(
            &book,
            &requests,
            &syntheses(&responses),
            "2026-12-14T00:00:00Z"
        ),
        Err(Error::ReversedClip {
            request: "chapter-002-001".into(),
            mark: "s3".into(),
        })
    );
}

#[test]
fn ruby_after_a_dropped_gaiji_is_not_moved_onto_the_characters_before_it() {
    let book = parse_aozora(
        "題\n著\n\n　そこの※［＃「虫＋廷」、第3水準1-91-43］《やんま》を見た。\n　髪を※［＃「てへん＋劣」、第3水準1-84-77］《むし》る。\n",
    );
    let sentences: Vec<&Sentence> = book.chapters[0].sentences().collect();
    assert_eq!(sentences[0].0, [text("そこのを見た。")]);
    assert_eq!(sentences[1].0, [text("髪をる。")]);
    assert_eq!(book.dropped_gaiji, 2);
}

#[test]
fn ruby_with_bar_right_after_a_dropped_gaiji_is_kept() {
    let book =
        parse_aozora("題\n著\n\n　※［＃「虫＋廷」、第3水準1-91-43］｜東京《とうきょう》へ行く。\n");
    let sentences: Vec<&Sentence> = book.chapters[0].sentences().collect();
    assert_eq!(
        sentences[0].0,
        [ruby("東京", "とうきょう"), text("へ行く。")]
    );
    assert_eq!(book.dropped_gaiji, 1);
}

#[test]
fn ruby_on_non_kanji_right_after_a_dropped_gaiji_is_kept() {
    let book =
        parse_aozora("題\n著\n\n　※［＃「虫＋廷」、第3水準1-91-43］ABC《エービーシー》を読む。\n");
    let sentences: Vec<&Sentence> = book.chapters[0].sentences().collect();
    assert_eq!(
        sentences[0].0,
        [ruby("ABC", "エービーシー"), text("を読む。")]
    );
    assert_eq!(book.dropped_gaiji, 1);
}

#[test]
fn ruby_whose_base_includes_a_dropped_gaiji_is_dropped() {
    let book = parse_aozora(
        "題\n著\n\n　※［＃「虫＋廷」、第3水準1-91-43］東京《やんまとうきょう》へ行く。\n　｜大※［＃「虫＋廷」、第3水準1-91-43］《おおやんま》を見た。\n",
    );
    let sentences: Vec<&Sentence> = book.chapters[0].sentences().collect();
    assert_eq!(sentences[0].0, [text("東京へ行く。")]);
    assert_eq!(sentences[1].0, [text("大を見た。")]);
    assert_eq!(book.dropped_gaiji, 2);
}

#[test]
fn ruby_around_a_dropped_gaiji_is_dropped_only_when_its_base_includes_the_gaiji() {
    let table: [(&str, Vec<Segment>); 30] = [
        (
            "G｜東京《とうきょう》。",
            vec![ruby("東京", "とうきょう"), text("。")],
        ),
        ("G東京《とうきょう》。", vec![text("東京。")]),
        (
            "Gとんぼ《トンボ》。",
            vec![ruby("とんぼ", "トンボ"), text("。")],
        ),
        (
            "GABC《エービーシー》。",
            vec![ruby("ABC", "エービーシー"), text("。")],
        ),
        ("G東京。", vec![text("東京。")]),
        (
            "G《やんま》｜東京《とうきょう》。",
            vec![ruby("東京", "とうきょう"), text("。")],
        ),
        (
            "G《やんま》東京《とうきょう》。",
            vec![ruby("東京", "とうきょう"), text("。")],
        ),
        (
            "G《やんま》とんぼ《トンボ》。",
            vec![ruby("とんぼ", "トンボ"), text("。")],
        ),
        (
            "G《やんま》ABC《エービーシー》。",
            vec![ruby("ABC", "エービーシー"), text("。")],
        ),
        ("G《やんま》東京。", vec![text("東京。")]),
        (
            "のG｜東京《とうきょう》。",
            vec![text("の"), ruby("東京", "とうきょう"), text("。")],
        ),
        ("のG東京《とうきょう》。", vec![text("の東京。")]),
        ("のGとんぼ《トンボ》。", vec![text("のとんぼ。")]),
        (
            "のGABC《エービーシー》。",
            vec![text("の"), ruby("ABC", "エービーシー"), text("。")],
        ),
        ("のG東京。", vec![text("の東京。")]),
        (
            "のG《やんま》｜東京《とうきょう》。",
            vec![text("の"), ruby("東京", "とうきょう"), text("。")],
        ),
        (
            "のG《やんま》東京《とうきょう》。",
            vec![text("の"), ruby("東京", "とうきょう"), text("。")],
        ),
        (
            "のG《やんま》とんぼ《トンボ》。",
            vec![text("の"), ruby("とんぼ", "トンボ"), text("。")],
        ),
        (
            "のG《やんま》ABC《エービーシー》。",
            vec![text("の"), ruby("ABC", "エービーシー"), text("。")],
        ),
        ("のG《やんま》東京。", vec![text("の東京。")]),
        (
            "大G｜東京《とうきょう》。",
            vec![text("大"), ruby("東京", "とうきょう"), text("。")],
        ),
        ("大G東京《とうきょう》。", vec![text("大東京。")]),
        (
            "大Gとんぼ《トンボ》。",
            vec![text("大"), ruby("とんぼ", "トンボ"), text("。")],
        ),
        (
            "大GABC《エービーシー》。",
            vec![text("大"), ruby("ABC", "エービーシー"), text("。")],
        ),
        ("大G東京。", vec![text("大東京。")]),
        (
            "大G《おおやんま》｜東京《とうきょう》。",
            vec![text("大"), ruby("東京", "とうきょう"), text("。")],
        ),
        (
            "大G《おおやんま》東京《とうきょう》。",
            vec![text("大"), ruby("東京", "とうきょう"), text("。")],
        ),
        (
            "大G《おおやんま》とんぼ《トンボ》。",
            vec![text("大"), ruby("とんぼ", "トンボ"), text("。")],
        ),
        (
            "大G《おおやんま》ABC《エービーシー》。",
            vec![text("大"), ruby("ABC", "エービーシー"), text("。")],
        ),
        ("大G《おおやんま》東京。", vec![text("大東京。")]),
    ];
    let failures: Vec<String> = table
        .into_iter()
        .filter_map(|(line, expected)| {
            let line = line.replace('G', "※［＃「虫＋廷」、第3水準1-91-43］");
            let book = parse_aozora(&format!("題\n著\n\n　{line}\n"));
            let actual = (
                book.chapters[0].sentences().next()?.0.clone(),
                book.dropped_gaiji,
            );
            (actual != (expected.clone(), 1)).then(|| format!("{line}: {actual:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn chapter_whose_clips_are_all_zero_length_has_only_its_xhtml() {
    let book = parse_aozora(SOURCE);
    let requests = google_requests(&book).unwrap();
    let mut responses: HashMap<String, String> = requests
        .iter()
        .map(|r| (r.name.clone(), fake_response(&r.ssml, b"mp3", 1_000)))
        .collect();
    set_mark_time(&mut responses, "chapter-003-001", "s2", 0.0);
    set_mark_time(&mut responses, "chapter-003-001", END_MARK, 0.0);
    let bytes = build_epub(
        &book,
        &requests,
        &syntheses(&responses),
        "2026-12-14T00:00:00Z",
    )
    .unwrap();
    let mut epub = open_epub(bytes);
    assert!(epub.index_for_name("EPUB/chapter-003.xhtml").is_some());
    assert!(epub.index_for_name("EPUB/chapter-003.smil").is_none());
    assert!(epub.index_for_name("EPUB/chapter-003-001.mp3").is_none());

    let opf = entry(&mut epub, "EPUB/package.opf");
    let doc = roxmltree::Document::parse(&opf).unwrap();
    let chapter = doc
        .descendants()
        .find(|n| n.attribute("id") == Some("chapter-003"))
        .unwrap();
    assert_eq!(chapter.attribute("media-overlay"), None);
    assert!(!opf.contains("chapter-003-smil"));
    assert!(!opf.contains("chapter-003-001"));
    let spine: Vec<&str> = doc
        .descendants()
        .filter(|n| n.has_tag_name("itemref"))
        .map(|n| n.attribute("idref").unwrap())
        .collect();
    assert_eq!(spine, ["chapter-001", "chapter-002", "chapter-003"]);
}
