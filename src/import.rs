use anyhow::{Context, Result, bail};
use std::fs;
use std::path::Path;
use std::process::Command;

const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

pub fn read_lesson_file(path: &Path) -> Result<String> {
    if !path.exists() {
        bail!("file does not exist: {}", path.display());
    }
    if !path.is_file() {
        bail!("not a file: {}", path.display());
    }
    let metadata = fs::metadata(path)?;
    if metadata.len() > MAX_FILE_BYTES {
        bail!("file is too large (limit 8 MB)");
    }
    let extension = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("")
        .to_lowercase();
    match extension.as_str() {
        "md" | "markdown" | "txt" | "text" => {
            let text =
                fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            if text.trim().is_empty() {
                bail!("the lesson file is empty");
            }
            Ok(text)
        }
        "pdf" => read_pdf(path),
        "docx" => read_docx(path),
        other => bail!("unsupported file type {other:?}; use markdown, text, PDF, or DOCX"),
    }
}

fn read_pdf(path: &Path) -> Result<String> {
    let output = Command::new("pdftotext")
        .arg("-layout")
        .arg(path)
        .arg("-")
        .output()
        .context("running pdftotext (install poppler to import PDFs)")?;
    if !output.status.success() {
        bail!("pdftotext could not read this PDF");
    }
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    if text.trim().is_empty() {
        bail!("the PDF has no extractable text (it may be scanned images)");
    }
    Ok(text)
}

fn read_docx(path: &Path) -> Result<String> {
    let output = Command::new("unzip")
        .args(["-p"])
        .arg(path)
        .arg("word/document.xml")
        .output()
        .context("running unzip to read the DOCX")?;
    if !output.status.success() {
        bail!("could not read the DOCX document body");
    }
    let xml = String::from_utf8_lossy(&output.stdout);
    let text = strip_xml(&xml);
    if text.trim().is_empty() {
        bail!("the DOCX has no readable text");
    }
    Ok(text)
}

fn strip_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len() / 3);
    let mut in_tag = false;
    for character in input.chars() {
        match character {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(character),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn strips_docx_xml() {
        let xml = "<w:p><w:r><w:t>Vectors &amp; matrices</w:t></w:r></w:p>";
        let text = strip_xml(xml);
        assert!(text.contains("Vectors & matrices"));
        assert!(!text.contains("<w:p>"));
    }
}
