use crate::text::PushFormat;
use crate::webtools::strip_html;
use anyhow::{Context, Result, bail};
use roxmltree::Document;
use serde_json::Value;
use std::fs;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 800_000;

const TEXT_EXTENSIONS: &[&str] = &[
    "md", "markdown", "txt", "text", "tex", "latex", "bib", "rst", "org", "csv", "tsv", "c", "h",
    "cpp", "hpp", "py", "java", "js", "ts", "rs", "sql", "r", "rmd", "qmd", "m", "jl",
];

pub fn is_supported_file(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("")
        .to_lowercase();
    TEXT_EXTENSIONS.contains(&extension.as_str())
        || matches!(
            extension.as_str(),
            "pdf"
                | "docx"
                | "docm"
                | "dotx"
                | "doc"
                | "odt"
                | "rtf"
                | "pptx"
                | "pptm"
                | "ppsx"
                | "potx"
                | "ppt"
                | "odp"
                | "xlsx"
                | "xlsm"
                | "xltx"
                | "xls"
                | "ods"
                | "epub"
                | "html"
                | "htm"
                | "ipynb"
                | "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "tif"
                | "tiff"
                | "bmp"
        )
}

pub fn read_lesson_file(path: &Path) -> Result<String> {
    if !path.exists() {
        bail!("file does not exist: {}", path.display());
    }
    if !path.is_file() {
        bail!("not a file: {}", path.display());
    }
    let metadata = fs::metadata(path)?;
    if metadata.len() > MAX_FILE_BYTES {
        bail!("file is too large (limit 50 MB)");
    }
    let extension = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("")
        .to_lowercase();
    if TEXT_EXTENSIONS.contains(&extension.as_str()) {
        return read_text(path);
    }
    match extension.as_str() {
        "html" | "htm" => read_html(path),
        "pdf" => read_pdf(path),
        "docx" | "docm" | "dotx" => read_docx(path),
        "pptx" | "pptm" | "ppsx" | "potx" => read_pptx(path),
        "xlsx" | "xlsm" | "xltx" => read_xlsx(path),
        "odt" | "odp" | "ods" => read_odf(path, &extension),
        "epub" => read_epub(path),
        "rtf" => read_rtf(path),
        "ipynb" => read_ipynb(path),
        "doc" | "ppt" | "xls" => read_legacy(path, &extension),
        "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff" | "bmp" => read_image(path),
        other => bail!(
            "unsupported file type {other:?}; use PDF, Office/OpenDocument, EPUB, HTML, RTF, notebook, image, or plain text"
        ),
    }
}

fn read_text(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    finish_text(&text, &format!("{}", path.display()))
}

fn read_html(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    finish_text(&strip_html(&text), &format!("{}", path.display()))
}

fn read_pdf(path: &Path) -> Result<String> {
    let text = pdf_extract::extract_text(path).ok();
    if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
        return finish_text(&text, "PDF");
    }
    read_pdf_with_ocr(path).with_context(|| {
        format!(
            "the PDF {} has no text layer, and OCR could not recover it",
            path.display()
        )
    })
}

fn read_pdf_with_ocr(path: &Path) -> Result<String> {
    const MAX_OCR_PAGES: usize = 50;
    let data = fs::read(path).with_context(|| format!("reading the PDF {}", path.display()))?;
    let pdf = pdf_render::pdf_syntax::Pdf::new(data)
        .map_err(|error| anyhow::anyhow!("opening the PDF {}: {error:?}", path.display()))?;
    let pages = pdf.pages();
    if pages.is_empty() {
        bail!("the PDF has no pages");
    }
    let engine = ocr_engine()?;
    let mut out = String::new();
    let mut skipped = 0_usize;
    for (index, page) in pages.iter().enumerate() {
        if index >= MAX_OCR_PAGES {
            out.push_format(format_args!(
                "\n\n_OCR stopped after {MAX_OCR_PAGES} pages._\n"
            ));
            break;
        }
        let (page_width, page_height) = page.render_dimensions();
        let scale = (2200.0_f32 / page_width.max(page_height)).clamp(0.8, 2.0);
        let pixmap = pdf_render::render(
            page,
            &pdf_render::pdf_interpret::InterpreterSettings::default(),
            &pdf_render::RenderSettings {
                x_scale: scale,
                y_scale: scale,
                ..pdf_render::RenderSettings::default()
            },
        );
        let width = u32::from(pixmap.width());
        let height = u32::from(pixmap.height());
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for pixel in pixmap.data_as_u8_slice().as_chunks::<4>().0 {
            let alpha = u16::from(pixel[3]);
            let over_white = |channel: u8| (u16::from(channel) + (255 - alpha)).min(255) as u8;
            rgb.push(over_white(pixel[0]));
            rgb.push(over_white(pixel[1]));
            rgb.push(over_white(pixel[2]));
        }
        let image = image::RgbImage::from_raw(width, height, rgb)
            .context("preparing the PDF page for OCR")?;
        match ocr_rgb(&engine, &image) {
            Ok(text) if !text.trim().is_empty() => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_format(format_args!("## Page {}\n\n{}\n", index + 1, text.trim()));
            }
            Ok(_) => {}
            Err(_) => skipped += 1,
        }
    }
    if skipped > 0 {
        out.push_format(format_args!(
            "\n\n_OCR skipped {skipped} page(s) that could not be read._\n"
        ));
    }
    if out.trim().is_empty() {
        bail!("the PDF has no extractable text and OCR found nothing");
    }
    finish_text(&out, "PDF OCR")
}

fn read_docx(path: &Path) -> Result<String> {
    let xml = unzip_entry_text(path, "word/document.xml")?;
    finish_text(&strip_xml(&xml), "DOCX")
}

fn read_pptx(path: &Path) -> Result<String> {
    let entries = unzip_entries(path)?;
    let slides = numbered_entries(&entries, "ppt/slides/slide", ".xml");
    if slides.is_empty() {
        bail!("the PPTX has no slides");
    }
    let mut out = String::new();
    for (number, entry) in slides {
        let text = strip_xml(&unzip_entry_text(path, entry)?);
        if !text.trim().is_empty() {
            out.push_format(format_args!("## Slide {number}\n\n{text}\n\n"));
        }
        if let Some(note_entry) = slide_notes_entry(path, number)
            && let Ok(xml) = unzip_entry_text(path, &note_entry)
        {
            let note = strip_xml(&xml);
            if !note.is_empty() && note != number.to_string() {
                out.push_format(format_args!("### Speaker notes\n\n{note}\n\n"));
            }
        }
    }
    finish_text(&out, "PPTX")
}

fn slide_notes_entry(path: &Path, slide: u32) -> Option<String> {
    let relationships =
        unzip_entry_text(path, &format!("ppt/slides/_rels/slide{slide}.xml.rels")).ok()?;
    let document = Document::parse(&relationships).ok()?;
    let target = document
        .descendants()
        .filter(|node| node.tag_name().name() == "Relationship")
        .find(|node| {
            node.attribute("Type")
                .is_some_and(|kind| kind.ends_with("/notesSlide"))
        })?
        .attribute("Target")?;
    Some(normalize_zip_path("ppt/slides", target))
}

fn normalize_zip_path(base: &str, target: &str) -> String {
    let mut parts = base.split('/').collect::<Vec<_>>();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

fn read_xlsx(path: &Path) -> Result<String> {
    let entries = unzip_entries(path)?;
    let shared = if entries.iter().any(|entry| entry == "xl/sharedStrings.xml") {
        shared_strings(&unzip_entry_text(path, "xl/sharedStrings.xml")?)?
    } else {
        Vec::new()
    };
    let sheets = numbered_entries(&entries, "xl/worksheets/sheet", ".xml");
    if sheets.is_empty() {
        bail!("the XLSX has no worksheets");
    }
    let mut out = String::new();
    for (number, entry) in sheets {
        let xml = unzip_entry_text(path, entry)?;
        let rows = worksheet_rows(&xml, &shared)?;
        if !rows.is_empty() {
            out.push_format(format_args!("## Sheet {number}\n\n{}\n\n", rows.join("\n")));
        }
    }
    finish_text(&out, "XLSX")
}

fn shared_strings(xml: &str) -> Result<Vec<String>> {
    let document = Document::parse(xml).context("parsing xl/sharedStrings.xml")?;
    let mut strings = Vec::new();
    for item in document
        .descendants()
        .filter(|node| node.tag_name().name() == "si")
    {
        let text = item
            .descendants()
            .filter(|node| node.tag_name().name() == "t")
            .filter_map(|node| node.text())
            .collect::<Vec<_>>()
            .join("");
        strings.push(text);
    }
    Ok(strings)
}

fn worksheet_rows(xml: &str, shared: &[String]) -> Result<Vec<String>> {
    let document = Document::parse(xml).context("parsing an XLSX worksheet")?;
    let mut rows = Vec::new();
    for row in document
        .descendants()
        .filter(|node| node.tag_name().name() == "row")
    {
        let mut cells = Vec::new();
        for cell in row.children().filter(|node| node.tag_name().name() == "c") {
            let kind = cell.attribute("t").unwrap_or("");
            let value = if kind == "inlineStr" {
                cell.descendants()
                    .filter(|node| node.tag_name().name() == "t")
                    .filter_map(|node| node.text())
                    .collect::<Vec<_>>()
                    .join("")
            } else {
                cell.children()
                    .find(|node| node.tag_name().name() == "v")
                    .and_then(|node| node.text())
                    .unwrap_or("")
                    .to_owned()
            };
            let value = if kind == "s" {
                value
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| shared.get(index))
                    .cloned()
                    .unwrap_or_default()
            } else if kind == "b" {
                if value == "1" { "TRUE" } else { "FALSE" }.to_owned()
            } else {
                value
            };
            cells.push(clean_cell(&value));
        }
        if cells.iter().any(|cell| !cell.is_empty()) {
            rows.push(cells.join("\t"));
        }
    }
    Ok(rows)
}

fn read_odf(path: &Path, extension: &str) -> Result<String> {
    let xml = unzip_entry_text(path, "content.xml")?;
    finish_text(&strip_xml(&xml), extension)
}

fn read_epub(path: &Path) -> Result<String> {
    let entries = unzip_entries(path)?;
    let chapters = entries
        .into_iter()
        .filter(|entry| {
            let lower = entry.to_lowercase();
            let extension = Path::new(entry)
                .extension()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or("");
            !lower.starts_with("meta-inf/")
                && ["xhtml", "html", "htm"]
                    .iter()
                    .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
        .collect::<Vec<_>>();
    if chapters.is_empty() {
        bail!("the EPUB has no HTML chapters");
    }
    let mut out = String::new();
    for entry in chapters {
        let html = unzip_entry_text(path, &entry)?;
        let text = strip_html(&html);
        if !text.trim().is_empty() {
            out.push_format(format_args!("## {entry}\n\n{text}\n\n"));
        }
    }
    finish_text(&out, "EPUB")
}

fn read_rtf(path: &Path) -> Result<String> {
    let raw = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    finish_text(&strip_rtf(&raw), "RTF")
}

fn read_ipynb(path: &Path) -> Result<String> {
    let raw = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let value: Value = serde_json::from_str(&raw).context("parsing the notebook JSON")?;
    let cells = value
        .get("cells")
        .and_then(Value::as_array)
        .context("the notebook has no cells array")?;
    let mut out = String::new();
    for cell in cells {
        let kind = cell
            .get("cell_type")
            .and_then(Value::as_str)
            .unwrap_or("markdown");
        let source = notebook_source(cell.get("source"));
        if source.trim().is_empty() {
            continue;
        }
        if kind == "code" {
            out.push_format(format_args!("```\n{source}\n```\n\n"));
        } else {
            out.push_str(&source);
            out.push_str("\n\n");
        }
    }
    finish_text(&out, "notebook")
}

fn notebook_source(source: Option<&Value>) -> String {
    match source {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn read_legacy(path: &Path, extension: &str) -> Result<String> {
    let text = office_oxide::extract_text(path)
        .with_context(|| format!("reading the legacy .{extension} file {}", path.display()))?;
    if text.trim().is_empty() {
        bail!("the legacy .{extension} file has no readable text");
    }
    finish_text(&text, extension)
}

fn ocr_engine() -> Result<ocrs::OcrEngine> {
    let detection =
        rten::Model::load_static_slice(include_bytes!("../assets/ocr/text-detection.onnx"))
            .context("loading the bundled OCR detection model")?;
    let recognition =
        rten::Model::load_static_slice(include_bytes!("../assets/ocr/text-recognition.onnx"))
            .context("loading the bundled OCR recognition model")?;
    ocrs::OcrEngine::new(ocrs::OcrEngineParams {
        detection_model: Some(detection),
        recognition_model: Some(recognition),
        ..ocrs::OcrEngineParams::default()
    })
    .context("starting the bundled OCR engine")
}

fn ocr_rgb(engine: &ocrs::OcrEngine, image: &image::RgbImage) -> Result<String> {
    let source = ocrs::ImageSource::from_bytes(image.as_raw(), image.dimensions())
        .context("preparing the image for OCR")?;
    let input = engine
        .prepare_input(source)
        .context("preparing the OCR input")?;
    engine.get_text(&input).context("recognizing the image")
}

fn read_image(path: &Path) -> Result<String> {
    let engine = ocr_engine()?;
    let image = image::open(path)
        .with_context(|| format!("opening the image {}", path.display()))?
        .into_rgb8();
    let text = ocr_rgb(&engine, &image)?;
    finish_text(&text, &format!("image {}", path.display()))
}

fn unzip_entries(path: &Path) -> Result<Vec<String>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let archive = zip::ZipArchive::new(file)
        .with_context(|| format!("reading the archive {}", path.display()))?;
    Ok(archive.file_names().map(str::to_owned).collect())
}

fn unzip_entry_text(path: &Path, entry: &str) -> Result<String> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("reading the archive {}", path.display()))?;
    let mut file = archive
        .by_name(entry)
        .with_context(|| format!("could not find {entry} in {}", path.display()))?;
    let mut text = String::new();
    file.read_to_string(&mut text)
        .with_context(|| format!("reading {entry} from {}", path.display()))?;
    Ok(text)
}

fn numbered_entries<'a>(entries: &'a [String], prefix: &str, suffix: &str) -> Vec<(u32, &'a str)> {
    let mut selected = entries
        .iter()
        .filter_map(|entry| {
            let rest = entry.strip_prefix(prefix)?.strip_suffix(suffix)?;
            let number = rest.parse::<u32>().ok()?;
            Some((number, entry.as_str()))
        })
        .collect::<Vec<_>>();
    selected.sort_by_key(|(number, _)| *number);
    selected
}

fn strip_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len() / 3);
    let mut characters = input.chars().peekable();
    let mut cell_depth = 0_usize;
    while let Some(character) = characters.next() {
        if character == '<' {
            let mut tag = String::new();
            for next in characters.by_ref() {
                if next == '>' {
                    break;
                }
                tag.push(next);
            }
            let tag = tag.trim();
            if tag.starts_with('?') || tag.starts_with('!') {
                continue;
            }
            let closing = tag.starts_with('/');
            let self_closing = tag.ends_with('/');
            let name = tag
                .trim_start_matches('/')
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('/');
            let local = name.rsplit(':').next().unwrap_or(name);
            let cell = matches!(local, "tc" | "td" | "table-cell");
            if closing && cell {
                cell_depth = cell_depth.saturating_sub(1);
                out.push('\t');
            } else if !closing && !self_closing && cell {
                cell_depth += 1;
            } else if local == "br" || local == "line-break" {
                out.push('\n');
            } else if local == "tab" {
                out.push('\t');
            } else if self_closing && local == "s" {
                out.push(' ');
            } else if closing
                && matches!(
                    local,
                    "p" | "row" | "tr" | "table-row" | "h" | "list-item" | "page"
                )
            {
                if local == "p" && cell_depth > 0 {
                    out.push(' ');
                } else {
                    out.push('\n');
                }
            }
        } else {
            out.push(character);
        }
    }
    clean_markup_text(&decode_entities(&out))
}

fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        if character != '&' {
            out.push(character);
            continue;
        }
        let mut entity = String::new();
        let mut terminated = false;
        while let Some(&next) = characters.peek() {
            if next == ';' {
                characters.next();
                terminated = true;
                break;
            }
            if entity.len() >= 10 || !(next.is_ascii_alphanumeric() || next == '#') {
                break;
            }
            entity.push(characters.next().unwrap_or(' '));
        }
        let decoded = if terminated {
            match entity.as_str() {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                numeric if numeric.starts_with("#x") => u32::from_str_radix(&numeric[2..], 16)
                    .ok()
                    .and_then(char::from_u32),
                numeric if numeric.starts_with('#') => {
                    numeric[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some(character) = decoded {
            out.push(character);
        } else {
            out.push('&');
            out.push_str(&entity);
            if terminated {
                out.push(';');
            }
        }
    }
    out
}

fn strip_rtf(input: &str) -> String {
    let mut out = String::new();
    let mut characters = input.chars().peekable();
    let mut depth = 0_usize;
    let mut skip_depth: Option<usize> = None;
    while let Some(character) = characters.next() {
        match character {
            '{' => depth += 1,
            '}' => {
                if skip_depth == Some(depth) {
                    skip_depth = None;
                }
                depth = depth.saturating_sub(1);
            }
            '\\' => {
                let Some(next) = characters.next() else {
                    break;
                };
                match next {
                    '\\' | '{' | '}' => {
                        if skip_depth.is_none() {
                            out.push(next);
                        }
                    }
                    '\'' => {
                        let high = characters.next();
                        let low = characters.next();
                        if skip_depth.is_none()
                            && let (Some(high), Some(low)) = (high, low)
                            && let Ok(byte) = u8::from_str_radix(&format!("{high}{low}"), 16)
                        {
                            out.push(byte as char);
                        }
                    }
                    '*' => {
                        if skip_depth.is_none() {
                            skip_depth = Some(depth);
                        }
                    }
                    _ if next.is_ascii_alphabetic() => {
                        let mut word = String::from(next);
                        while characters.peek().is_some_and(char::is_ascii_alphabetic) {
                            if let Some(c) = characters.next() {
                                word.push(c);
                            }
                        }
                        let mut number = String::new();
                        if characters.peek() == Some(&'-') {
                            number.push(characters.next().unwrap_or('-'));
                        }
                        while characters.peek().is_some_and(char::is_ascii_digit) {
                            if let Some(c) = characters.next() {
                                number.push(c);
                            }
                        }
                        if characters.peek() == Some(&' ') {
                            characters.next();
                        }
                        if skip_depth.is_none() {
                            if word == "par" || word == "line" {
                                out.push('\n');
                            } else if word == "tab" {
                                out.push('\t');
                            } else if word == "u" {
                                if let Ok(value) = number.parse::<i64>()
                                    && let Some(character) = char::from_u32(value as u32)
                                {
                                    out.push(character);
                                }
                                characters.next();
                            } else if is_rtf_destination(&word) {
                                skip_depth = Some(depth);
                            }
                        }
                    }
                    _ => {
                        if skip_depth.is_none() && next == '~' {
                            out.push(' ');
                        }
                    }
                }
            }
            '\r' | '\n' => {}
            _ => {
                if skip_depth.is_none() {
                    out.push(character);
                }
            }
        }
    }
    clean_markup_text(&out)
}

fn is_rtf_destination(word: &str) -> bool {
    matches!(
        word,
        "fonttbl"
            | "colortbl"
            | "stylesheet"
            | "info"
            | "pict"
            | "object"
            | "header"
            | "footer"
            | "rsidtbl"
            | "generator"
            | "listtable"
            | "listoverridetable"
            | "xmlnstbl"
            | "themedata"
            | "datastore"
            | "latentstyles"
            | "defchp"
            | "defpap"
    )
}

fn clean_cell(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_markup_text(value: &str) -> String {
    let mut lines = Vec::new();
    let mut previous_blank = false;
    for line in value.replace('\r', "\n").lines() {
        let cells = line.split('\t').map(clean_cell).collect::<Vec<_>>();
        let line = cells.join("\t").trim_end().to_owned();
        if line.trim().is_empty() {
            if !previous_blank && !lines.is_empty() {
                lines.push(String::new());
                previous_blank = true;
            }
        } else {
            lines.push(line);
            previous_blank = false;
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

fn finish_text(text: &str, description: &str) -> Result<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        bail!("{description} has no readable text");
    }
    if trimmed.chars().count() > MAX_TEXT_CHARS {
        let mut capped: String = trimmed.chars().take(MAX_TEXT_CHARS).collect();
        capped.push_str("\n\n[truncated]");
        Ok(capped)
    } else {
        Ok(trimmed.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    #[test]
    fn reads_markdown_and_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lesson.md");
        fs::write(&path, "# Vectors\n\nRead this.").unwrap();
        assert!(read_lesson_file(&path).unwrap().contains("Vectors"));
        let path = dir.path().join("lesson.txt");
        fs::write(&path, "Limits").unwrap();
        assert_eq!(read_lesson_file(&path).unwrap(), "Limits");
    }

    #[test]
    fn recognises_common_school_extensions() {
        for name in [
            "slides.pptx",
            "slides.pptm",
            "slides.ppsx",
            "reading.Rmd",
            "handout.pdf",
            "notes.docx",
            "notes.docm",
            "notes.odt",
            "slides.odp",
            "data.xlsx",
            "data.xlsm",
            "data.ods",
            "data.csv",
            "notes.rtf",
            "book.epub",
            "notebook.ipynb",
            "reading.html",
            "diagram.png",
            "legacy.doc",
            "legacy.ppt",
            "legacy.xls",
        ] {
            assert!(
                is_supported_file(Path::new(name)),
                "{name} should be supported"
            );
        }
        assert!(!is_supported_file(Path::new("app.exe")));
    }

    #[test]
    fn rejects_unknown_and_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lesson.exe");
        fs::write(&path, "nope").unwrap();
        assert!(read_lesson_file(&path).is_err());
        let path = dir.path().join("empty.md");
        fs::write(&path, "   ").unwrap();
        assert!(read_lesson_file(&path).is_err());
    }

    #[test]
    fn strips_docx_xml_with_paragraph_breaks() {
        let xml = "<w:p><w:r><w:t>Vectors &amp; matrices</w:t></w:r></w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p>";
        let text = strip_xml(xml);
        assert!(text.contains("Vectors & matrices"));
        assert!(text.contains("Second"));
        assert!(!text.contains("<w:p>"));
        assert!(text.lines().count() >= 2);
    }

    #[test]
    fn reads_rtf_text_and_skips_destinations() {
        let rtf = r"{\rtf1\ansi{\fonttbl{\f0 Arial;}}\f0 Hello \par World \u233?}";
        let text = strip_rtf(rtf);
        assert!(text.contains("Hello"));
        assert!(text.contains("World"));
        assert!(!text.contains("Arial"));
        assert!(text.contains('é'));
    }

    #[test]
    fn reads_notebook_cells() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lesson.ipynb");
        fs::write(
            &path,
            r##"{"cells":[{"cell_type":"markdown","source":["# Vectors\n","A vector."]},{"cell_type":"code","source":"x = 1"}]}"##,
        )
        .unwrap();
        let text = read_lesson_file(&path).unwrap();
        assert!(text.contains("# Vectors"));
        assert!(text.contains("```"));
        assert!(text.contains("x = 1"));
    }

    fn make_archive(files: &[(&str, &str)], name: &str) -> Option<PathBuf> {
        if Command::new("zip")
            .arg("-v")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
            || Command::new("unzip")
                .arg("-v")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_err()
        {
            return None;
        }
        let dir = tempfile::tempdir().ok()?;
        let source = dir.path().join("source");
        for (path, content) in files {
            let file = source.join(path);
            fs::create_dir_all(file.parent().unwrap()).ok()?;
            fs::write(file, content).ok()?;
        }
        let archive = dir.path().join(name);
        let status = Command::new("zip")
            .current_dir(&source)
            .args(["-qr"])
            .arg(&archive)
            .arg(".")
            .status()
            .ok()?;
        if !status.success() {
            return None;
        }
        let persisted = tempfile::tempdir().ok()?.keep().join(name);
        fs::copy(&archive, &persisted).ok()?;
        Some(persisted)
    }

    #[test]
    fn reads_pptx_slides_in_numeric_order() {
        let Some(path) = make_archive(
            &[
                (
                    "ppt/slides/slide1.xml",
                    "<p:sld><a:p><a:r><a:t>First slide</a:t></a:r></a:p></p:sld>",
                ),
                (
                    "ppt/slides/slide2.xml",
                    "<p:sld><a:p><a:r><a:t>Second slide</a:t></a:r></a:p></p:sld>",
                ),
                (
                    "ppt/slides/_rels/slide1.xml.rels",
                    r#"<Relationships><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#,
                ),
                (
                    "ppt/notesSlides/notesSlide1.xml",
                    "<p:notes><a:p><a:r><a:t>Speaker note</a:t></a:r></a:p></p:notes>",
                ),
            ],
            "lecture.pptx",
        ) else {
            return;
        };
        let text = read_lesson_file(&path).unwrap();
        assert!(text.contains("First slide"));
        assert!(text.contains("Second slide"));
        assert!(text.contains("Speaker note"));
        assert!(text.find("First slide").unwrap() < text.find("Second slide").unwrap());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn reads_xlsx_shared_strings_and_inline_values() {
        let Some(path) = make_archive(
            &[
                (
                    "xl/sharedStrings.xml",
                    r"<sst><si><t>Alpha</t></si><si><t>Beta</t></si></sst>",
                ),
                (
                    "xl/worksheets/sheet1.xml",
                    r#"<worksheet><sheetData><row><c t="s"><v>0</v></c><c t="s"><v>1</v></c></row><row><c><v>42</v></c><c t="inlineStr"><is><t>Gamma</t></is></c></row></sheetData></worksheet>"#,
                ),
            ],
            "grades.xlsx",
        ) else {
            return;
        };
        let text = read_lesson_file(&path).unwrap();
        assert!(text.contains("Alpha\tBeta"));
        assert!(text.contains("42\tGamma"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn reads_odf_and_epub_containers() {
        let Some(odt) = make_archive(
            &[(
                "content.xml",
                "<office:document-content><text:p>Lecture notes</text:p><table:table><table:table-row><table:table-cell><text:p>A</text:p></table:table-cell><table:table-cell><text:p>B</text:p></table:table-cell></table:table-row></table:table></office:document-content>",
            )],
            "notes.odt",
        ) else {
            return;
        };
        let text = read_lesson_file(&odt).unwrap();
        assert!(text.contains("Lecture notes"));
        assert!(text.contains("A\tB"));
        let _ = fs::remove_file(odt);
        let Some(epub) = make_archive(
            &[
                ("META-INF/container.xml", "<container/>"),
                (
                    "OEBPS/chapter1.xhtml",
                    "<html><body><h1>Chapter one</h1><p>Read this.</p></body></html>",
                ),
            ],
            "book.epub",
        ) else {
            return;
        };
        let text = read_lesson_file(&epub).unwrap();
        assert!(text.contains("Chapter one"));
        assert!(text.contains("Read this"));
        let _ = fs::remove_file(epub);
    }
}
