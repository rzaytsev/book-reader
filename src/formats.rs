use anyhow::{Context, Result, ensure};
use std::{fs::File, io::Read, path::Path, process::Command};

pub fn format(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "epub" => "EPUB",
        "pdf" => "PDF",
        "fb2" => "FB2",
        "zip"
            if path
                .file_stem()?
                .to_str()?
                .to_ascii_lowercase()
                .ends_with(".fb2") =>
        {
            "FB2.ZIP"
        }
        "md" | "markdown" => "Markdown",
        "txt" => "TXT",
        "djvu" | "djv" => "DjVu",
        _ => return None,
    })
}

pub fn archived_fb2(path: &Path) -> Result<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    let mut entries = archive.file_names_raw().enumerate().filter(|(_, raw)| {
        let name = String::from_utf8_lossy(raw);
        !name.starts_with("__MACOSX/")
            && !name
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .starts_with("._")
            && format(Path::new(name.as_ref())) == Some("FB2")
    });
    let (index, _) = entries.next().context("No FB2 book in this archive.")?;
    ensure!(
        entries.next().is_none(),
        "Extract the archive to choose between multiple FB2 books."
    );
    drop(entries);
    let mut bytes = Vec::new();
    const LIMIT: u64 = 256 * 1024 * 1024;
    archive
        .by_index(index)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "Archived FB2 exceeds 256 MiB.");
    Ok(bytes)
}

pub fn djvu(path: &Path) -> Result<tempfile::TempPath> {
    let tool = ["/opt/homebrew/bin/ddjvu", "/usr/local/bin/ddjvu"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .unwrap_or("ddjvu");
    let file = tempfile::Builder::new()
        .suffix(".pdf")
        .tempfile()?
        .into_temp_path();
    let output = Command::new(tool)
        .args(["-format=pdf", "-size=2400x2400", "-quality=90"])
        .arg(path.canonicalize()?)
        .arg(&file)
        .output()
        .context("Install DjVuLibre with brew install djvulibre to open DjVu files.")?;
    ensure!(
        output.status.success(),
        "DjVuLibre could not convert this book."
    );
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Source;
    #[test]
    fn archived_book() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Book.FB2.ZIP");
        assert_eq!(format(Path::new("other.zip")), None);
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("folder/book.FB2", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"<FictionBook><body><section><p>Hello</p></section></body></FictionBook>")
            .unwrap();
        zip.finish().unwrap();
        let (book, title, _) = Source::open(&path).unwrap();
        assert_eq!(title.as_ref(), "Book");
        assert!(book.load(0).is_ok());
    }
    #[test]
    #[ignore = "requires DjVuLibre and its sample file"]
    fn djvu_pages() {
        let (book, _, _) =
            Source::open(Path::new("/opt/homebrew/share/doc/djvu/lizard2002.djvu")).unwrap();
        assert!(book.len() > 1);
        let Source::Pdf { path, .. } = &book else {
            panic!()
        };
        let path = path.clone();
        assert!(crate::pdf::raster(&path, 1, 512).is_ok());
        drop(book);
        assert!(!path.exists());
    }
}
