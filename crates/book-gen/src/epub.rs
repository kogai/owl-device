use std::collections::HashMap;
use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::aozora::{Book, Chapter, ParagraphKind, Segment, Sentence};
use crate::ssml::{SynthesisRequest, END_MARK};
use crate::{chapter_name, escape, sentence_id, AudioFormat, Error, Synthesis};

const SMIL_FILE_EXTENSION: &str = "smil";
const SMIL_NAMESPACE: &str = "http://www.w3.org/ns/SMIL";
const OPS_NAMESPACE: &str = "http://www.idpf.org/2007/ops";
const XHTML_MEDIA_TYPE: &str = "application/xhtml+xml";

/// EPUB の中で、パッケージの文書・XHTML・SMIL・音声を平らに置くフォルダ。
/// 読み上げの機器（kogai/owl-goes-hoot）は、main ブランチの `device/core/src/book_file.rs` の `BookFilePath::resolve` のとおり、
/// SMIL の `audio` の `src` を本のフォルダの直下のファイルとしてだけ解決するので、フォルダを分けない。
/// 作った EPUB をその機器が読めるかは、このリポジトリでは確かめていない。
const CONTENT_DIR: &str = "EPUB";
const PACKAGE_FILE: &str = "package.opf";
const NAV_FILE: &str = "nav.xhtml";
const LANGUAGE: &str = "ja";

/// 合成の結果 1 つから取り出した音声と、文ごとの区間。
struct Synthesized {
    audio: Vec<u8>,
    format: AudioFormat,
    /// 文の id と、区間の始まりと終わり（ミリ秒）。
    clips: Vec<(String, u32, u32)>,
}

/// 本と、そのリクエストごとの合成の結果から、Media Overlays の付いた EPUB 3 の zip を作る。
/// `syntheses` は、リクエストの名前から、そのリクエストの合成の結果を引く。
/// 文の区間は、その文の `<mark>` の時刻から、次の文の `<mark>`（最後の文では `END_MARK`）の時刻までとする。
/// 区間の長さが 0 の文は、XHTML に置き、SMIL の `<par>` を作らない。文を持たない章は EPUB に入れない。
/// 区間を 1 つも持たない章は、XHTML だけを入れ、SMIL・音声・`media-overlay` の属性・その章の `media:duration` を作らない。
/// `modified` は OPF の `dcterms:modified` の値（`CCYY-MM-DDThh:mm:ssZ`）である。
pub fn build_epub(
    book: &Book,
    requests: &[SynthesisRequest],
    syntheses: &HashMap<String, Synthesis>,
    modified: &str,
) -> Result<Vec<u8>, Error> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut put = |name: &str, bytes: &[u8], options| -> Result<(), Error> {
        zip.start_file(name, options).map_err(zip_error)?;
        zip.write_all(bytes).map_err(|e| Error::Zip(e.to_string()))
    };
    // EPUB の OCF は、mimetype を最初の項目にし、圧縮しないことを求める。
    put("mimetype", b"application/epub+zip", stored)?;
    put(
        "META-INF/container.xml",
        container_xml().as_bytes(),
        deflated,
    )?;

    let mut manifest = Vec::new();
    let mut durations = Vec::new();
    for (index, chapter) in spoken_chapters(book) {
        let name = chapter_name(index);
        let chapter_requests: Vec<&SynthesisRequest> =
            requests.iter().filter(|r| r.chapter == index).collect();
        let synthesized = chapter_requests
            .iter()
            .map(|request| synthesized(request, syntheses))
            .collect::<Result<Vec<_>, _>>()?;
        let xhtml = chapter_xhtml_file(index);
        put(
            &content(&xhtml),
            chapter_xhtml(chapter).as_bytes(),
            deflated,
        )?;
        if synthesized.iter().all(|s| s.clips.is_empty()) {
            manifest.push(item(&name, &xhtml, XHTML_MEDIA_TYPE, ""));
            continue;
        }
        let mut clips = Vec::new();
        for (request, synthesized) in chapter_requests.into_iter().zip(synthesized) {
            let format = synthesized.format;
            let audio = format!("{}.{}", request.name, format.file_extension());
            put(&content(&audio), &synthesized.audio, stored)?;
            manifest.push(item(&request.name, &audio, format.media_type(), ""));
            clips.extend(
                synthesized
                    .clips
                    .into_iter()
                    .map(|(id, begin, end)| (id, audio.clone(), begin, end)),
            );
        }
        let smil = format!("{name}.{SMIL_FILE_EXTENSION}");
        let smil_id = format!("{name}-smil");
        put(
            &content(&smil),
            smil_document(&xhtml, &clips).as_bytes(),
            deflated,
        )?;
        manifest.push(item(
            &name,
            &xhtml,
            XHTML_MEDIA_TYPE,
            &format!(" media-overlay=\"{smil_id}\""),
        ));
        manifest.push(item(&smil_id, &smil, "application/smil+xml", ""));
        durations.push((smil_id, clips.iter().map(|c| c.3 - c.2).sum::<u32>()));
    }
    put(&content(NAV_FILE), nav_xhtml(book).as_bytes(), deflated)?;
    put(
        &content(PACKAGE_FILE),
        package_opf(book, &manifest, &durations, modified).as_bytes(),
        deflated,
    )?;
    Ok(zip.finish().map_err(zip_error)?.into_inner())
}

fn zip_error(e: zip::result::ZipError) -> Error {
    Error::Zip(e.to_string())
}

/// 文を 1 つ以上持つ章を、本の中の番号とともに返す。
fn spoken_chapters(book: &Book) -> impl Iterator<Item = (usize, &Chapter)> {
    book.chapters
        .iter()
        .enumerate()
        .filter(|(_, chapter)| chapter.sentences().next().is_some())
}

fn chapter_xhtml_file(chapter: usize) -> String {
    format!("{}.xhtml", chapter_name(chapter))
}

fn content(file: &str) -> String {
    format!("{CONTENT_DIR}/{file}")
}

fn item(id: &str, href: &str, media_type: &str, extra: &str) -> String {
    format!("<item id=\"{id}\" href=\"{href}\" media-type=\"{media_type}\"{extra}/>")
}

/// 合成の結果から、音声と文ごとの区間を取り出す。
fn synthesized(
    request: &SynthesisRequest,
    syntheses: &HashMap<String, Synthesis>,
) -> Result<Synthesized, Error> {
    let name = &request.name;
    let synthesis = syntheses
        .get(name)
        .ok_or_else(|| Error::MissingResponse(name.clone()))?;
    let times = &synthesis.marks;
    let time = |mark: &str| {
        times.get(mark).copied().ok_or_else(|| Error::MissingMark {
            request: name.clone(),
            mark: mark.into(),
        })
    };
    let ends = request
        .sentence_ids
        .iter()
        .skip(1)
        .map(String::as_str)
        .chain([END_MARK]);
    let mut clips = Vec::new();
    for (id, end_mark) in request.sentence_ids.iter().zip(ends) {
        let (begin, end) = (time(id)?, time(end_mark)?);
        if end < begin {
            return Err(Error::ReversedClip {
                request: name.clone(),
                mark: id.clone(),
            });
        }
        // 記号だけの文のように声にならない文は、本全体を作れなくするより、強調だけを飛ばす。
        if end > begin {
            clips.push((id.clone(), begin, end));
        }
    }
    Ok(Synthesized {
        audio: synthesis.audio.clone(),
        format: synthesis.format,
        clips,
    })
}

/// SMIL 3.0 の clock value（`時:分:秒.ミリ秒`）。
fn clock(ms: u32) -> String {
    let (s, ms) = (ms / 1000, ms % 1000);
    format!("{}:{:02}:{:02}.{ms:03}", s / 3600, s / 60 % 60, s % 60)
}

fn container_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n\
<rootfiles><rootfile full-path=\"{}\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n\
</container>\n",
        content(PACKAGE_FILE)
    )
}

fn xhtml_document(title: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n\
<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"{OPS_NAMESPACE}\" xml:lang=\"{LANGUAGE}\" lang=\"{LANGUAGE}\">\n\
<head><meta charset=\"UTF-8\"/><title>{}</title></head>\n<body>\n{body}</body>\n</html>\n",
        escape(title)
    )
}

fn chapter_xhtml(chapter: &Chapter) -> String {
    let mut body = String::from("<section epub:type=\"chapter\">\n");
    let mut index = 0;
    for paragraph in &chapter.paragraphs {
        let tag = match paragraph.kind {
            ParagraphKind::Heading => "h2",
            ParagraphKind::Body => "p",
            ParagraphKind::Break => {
                body.push_str("<hr/>\n");
                continue;
            }
        };
        body.push_str(&format!("<{tag}>"));
        for sentence in &paragraph.sentences {
            body.push_str(&format!(
                "<span id=\"{}\">{}</span>",
                sentence_id(index),
                sentence_xhtml(sentence)
            ));
            index += 1;
        }
        body.push_str(&format!("</{tag}>\n"));
    }
    body.push_str("</section>\n");
    xhtml_document(&chapter.title, &body)
}

fn sentence_xhtml(sentence: &Sentence) -> String {
    sentence
        .0
        .iter()
        .map(|s| match s {
            Segment::Text(text) => escape(text),
            Segment::Ruby { base, reading } => {
                format!("<ruby>{}<rt>{}</rt></ruby>", escape(base), escape(reading))
            }
        })
        .collect()
}

fn smil_document(xhtml: &str, clips: &[(String, String, u32, u32)]) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<smil xmlns=\"{SMIL_NAMESPACE}\" xmlns:epub=\"{OPS_NAMESPACE}\" version=\"3.0\">\n<body>\n\
<seq epub:textref=\"{xhtml}\" epub:type=\"chapter\">\n"
    );
    for (id, audio, begin, end) in clips {
        out.push_str(&format!(
            "<par id=\"par-{id}\"><text src=\"{xhtml}#{id}\"/><audio src=\"{audio}\" clipBegin=\"{}\" clipEnd=\"{}\"/></par>\n",
            clock(*begin),
            clock(*end)
        ));
    }
    out.push_str("</seq>\n</body>\n</smil>\n");
    out
}

fn nav_xhtml(book: &Book) -> String {
    let mut body = String::from("<nav epub:type=\"toc\">\n<ol>\n");
    for (index, chapter) in spoken_chapters(book) {
        body.push_str(&format!(
            "<li><a href=\"{}\">{}</a></li>\n",
            chapter_xhtml_file(index),
            escape(&chapter.title)
        ));
    }
    body.push_str("</ol>\n</nav>\n");
    xhtml_document(&book.title, &body)
}

fn package_opf(
    book: &Book,
    manifest: &[String],
    durations: &[(String, u32)],
    modified: &str,
) -> String {
    let total: u32 = durations.iter().map(|d| d.1).sum();
    let mut metadata = format!(
        "<dc:identifier id=\"book-id\">{}</dc:identifier>\n<dc:title>{}</dc:title>\n<dc:creator>{}</dc:creator>\n\
<dc:language>{LANGUAGE}</dc:language>\n<meta property=\"dcterms:modified\">{modified}</meta>\n\
<meta property=\"media:duration\">{}</meta>\n",
        escape(&format!("owl-device:{}:{}", book.author, book.title)),
        escape(&book.title),
        escape(&book.author),
        clock(total)
    );
    for (id, ms) in durations {
        metadata.push_str(&format!(
            "<meta property=\"media:duration\" refines=\"#{id}\">{}</meta>\n",
            clock(*ms)
        ));
    }
    let spine: String = spoken_chapters(book)
        .map(|(i, _)| format!("<itemref idref=\"{}\"/>\n", chapter_name(i)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"book-id\" xml:lang=\"{LANGUAGE}\">\n\
<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n{metadata}</metadata>\n\
<manifest>\n{}\n{}\n</manifest>\n<spine>\n{spine}</spine>\n</package>\n",
        item("nav", NAV_FILE, XHTML_MEDIA_TYPE, " properties=\"nav\""),
        manifest.join("\n")
    )
}
