use std::sync::{LazyLock, OnceLock};

use chrono::Datelike;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime};
use typst::syntax::{FileId, Source, VirtualPath};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, World};

static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));

// Embedded assets
static ARCA_JPEG: &[u8] = include_bytes!("../assets/arca.jpeg");

/// TeX Gyre Heros, a metric-compatible Helvetica clone (GUST Font License,
/// see `assets/fonts/GUST-FONT-LICENSE.txt`). The built-in templates ask for
/// Helvetica / Helvetica Neue, which only macOS ships; elsewhere these stand in
/// for them, so a PDF looks the same wherever it's made.
static FALLBACK_FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/texgyreheros-regular.otf"),
    include_bytes!("../assets/fonts/texgyreheros-bold.otf"),
];
/// The families [`FALLBACK_FONTS`] stand in for when they aren't installed.
const FALLBACK_FAMILIES: &[&str] = &["Helvetica", "Helvetica Neue"];

/// The fonts, loaded once: scanning the system font directories for every
/// render would dominate the time a render takes.
static FONTS: LazyLock<(LazyHash<FontBook>, Vec<Font>)> = LazyLock::new(|| {
    let (book, fonts) = load_fonts();
    (LazyHash::new(book), fonts)
});

pub struct InvoiceWorld {
    source: Source,
    /// Generated files the template can read (invoice data, QR, …).
    files: Vec<(&'static str, Bytes)>,
    now: OnceLock<Option<Datetime>>,
}

impl InvoiceWorld {
    pub fn new(source_text: &str, files: Vec<(&'static str, Vec<u8>)>) -> Self {
        let source = Source::new(
            FileId::new(None, VirtualPath::new("main.typ")),
            source_text.to_string(),
        );

        Self {
            source,
            files: files
                .into_iter()
                .map(|(name, bytes)| (name, Bytes::new(bytes)))
                .collect(),
            now: OnceLock::new(),
        }
    }
}

impl World for InvoiceWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &FONTS.0
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().as_rootless_path().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let path = id.vpath().as_rootless_path();
        let filename = path.to_string_lossy();

        // Check embedded assets
        match filename.as_ref() {
            "arca.jpeg" => Ok(Bytes::new(ARCA_JPEG.to_vec())),
            name => self
                .files
                .iter()
                .find(|(file, _)| *file == name)
                .map(|(_, bytes)| bytes.clone())
                .ok_or_else(|| FileError::NotFound(path.into())),
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        FONTS.1.get(index).cloned()
    }

    fn today(&self, _offset: Option<i64>) -> Option<Datetime> {
        *self.now.get_or_init(|| {
            let now = chrono::Local::now();
            Datetime::from_ymd(
                now.year(),
                now.month().try_into().ok()?,
                now.day().try_into().ok()?,
            )
        })
    }
}

fn load_fonts() -> (FontBook, Vec<Font>) {
    let mut book = FontBook::new();
    let mut fonts = Vec::new();

    let font_dirs = get_system_font_dirs();

    for dir in font_dirs {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if is_font_file(&path)
                    && let Ok(data) = std::fs::read(&path)
                {
                    let bytes = Bytes::new(data);
                    for font in Font::iter(bytes) {
                        book.push(font.info().clone());
                        fonts.push(font);
                    }
                }
            }
        }
    }

    add_fallback_fonts(&mut book, &mut fonts);
    (book, fonts)
}

/// Register [`FALLBACK_FONTS`] under each of [`FALLBACK_FAMILIES`] that no
/// installed font provides, and under their own name.
fn add_fallback_fonts(book: &mut FontBook, fonts: &mut Vec<Font>) {
    let missing: Vec<&str> = FALLBACK_FAMILIES
        .iter()
        .copied()
        .filter(|family| !book.contains_family(&family.to_lowercase()))
        .collect();
    for data in FALLBACK_FONTS {
        for font in Font::iter(Bytes::new(*data)) {
            for family in &missing {
                let mut info = font.info().clone();
                info.family = family.to_string();
                book.push(info);
                fonts.push(font.clone());
            }
            book.push(font.info().clone());
            fonts.push(font);
        }
    }
}

fn get_system_font_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();

    #[cfg(target_os = "macos")]
    {
        dirs.push("/System/Library/Fonts".into());
        dirs.push("/Library/Fonts".into());
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join("Library/Fonts"));
        }
    }

    #[cfg(target_os = "linux")]
    {
        dirs.push("/usr/share/fonts".into());
        dirs.push("/usr/local/share/fonts".into());
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join(".fonts"));
            dirs.push(home.join(".local/share/fonts"));
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(windir) = std::env::var_os("WINDIR") {
            dirs.push(std::path::PathBuf::from(windir).join("Fonts"));
        }
    }

    dirs
}

fn is_font_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc"))
        .unwrap_or(false)
}

pub fn compile_to_pdf(
    source: &str,
    files: Vec<(&'static str, Vec<u8>)>,
) -> Result<Vec<u8>, String> {
    let world = InvoiceWorld::new(source, files);

    let result = typst::compile(&world);

    if !result.warnings.is_empty() {
        for warning in &result.warnings {
            eprintln!("Warning: {}", warning.message);
        }
    }

    let document = result.output.map_err(|errors| {
        errors
            .iter()
            .map(|e| format!("{:?}: {}", e.severity, e.message))
            .collect::<Vec<_>>()
            .join("\n")
    })?;

    let options = typst_pdf::PdfOptions::default();
    let pdf = typst_pdf::pdf(&document, &options).map_err(|errors| {
        errors
            .iter()
            .map(|e| format!("{:?}: {}", e.severity, e.message))
            .collect::<Vec<_>>()
            .join("\n")
    })?;

    Ok(pdf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use typst::text::{FontStyle, FontVariant, FontWeight};

    #[test]
    fn fallback_fonts_stand_in_for_missing_helvetica() {
        let (mut book, mut fonts) = (FontBook::new(), Vec::new());
        add_fallback_fonts(&mut book, &mut fonts);
        for family in FALLBACK_FAMILIES {
            for weight in [FontWeight::REGULAR, FontWeight::BOLD] {
                let variant = FontVariant::new(FontStyle::Normal, weight, Default::default());
                let index = book.select(&family.to_lowercase(), variant).expect(family);
                assert_eq!(fonts[index].info().variant.weight, weight, "{family}");
            }
        }
        assert!(book.contains_family("tex gyre heros"));
    }

    #[test]
    fn installed_helvetica_wins_over_the_fallback() {
        let (mut book, mut fonts) = (FontBook::new(), Vec::new());
        let installed = Font::iter(Bytes::new(FALLBACK_FONTS[0])).next().unwrap();
        let mut info = installed.info().clone();
        info.family = "Helvetica".into();
        book.push(info);
        fonts.push(installed);

        add_fallback_fonts(&mut book, &mut fonts);
        assert_eq!(book.select_family("helvetica").count(), 1);
        assert_eq!(book.select_family("helvetica neue").count(), 2);
    }
}
