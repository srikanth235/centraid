//! What a document is to a member, by media type first and the title's extension second: Office
//! files sniff as ZIP or `octet-stream`, and a name is then the only thing that says what they are.
//! Ported from main's `crates/apps/docs/src/kind.rs`.

use crate::strings::{Locale, docs as words};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Image,
    Video,
    Audio,
    Spreadsheet,
    Presentation,
    Document,
    Other,
}

impl Kind {
    #[must_use]
    pub fn name(self, locale: Locale) -> String {
        match self {
            Self::Pdf => words::kind_pdf(locale),
            Self::Image => words::kind_image(locale),
            Self::Video => words::kind_video(locale),
            Self::Audio => words::kind_audio(locale),
            Self::Spreadsheet => words::kind_spreadsheet(locale),
            Self::Presentation => words::kind_presentation(locale),
            Self::Document => words::kind_document(locale),
            Self::Other => words::kind_other(locale),
        }
    }
    /// A kind the phone draws whole, a thumbnail on its card and the document at the head of its
    /// page: a PDF and an image.
    #[must_use]
    pub fn drawn_whole(self) -> bool {
        matches!(self, Self::Pdf | Self::Image)
    }
}

fn kind_from_media_type(media_type: &str) -> Option<Kind> {
    let t = media_type.split(';').next().unwrap_or_default().trim();
    if t == "application/pdf" {
        return Some(Kind::Pdf);
    }
    if t.starts_with("video/") {
        return Some(Kind::Video);
    }
    if t.starts_with("audio/") {
        return Some(Kind::Audio);
    }
    if t.starts_with("image/") {
        return Some(Kind::Image);
    }
    if t.contains("spreadsheet")
        || t == "application/vnd.ms-excel"
        || t == "text/csv"
        || t == "application/vnd.oasis.opendocument.spreadsheet"
    {
        return Some(Kind::Spreadsheet);
    }
    if t.contains("presentation")
        || t == "application/vnd.ms-powerpoint"
        || t == "application/vnd.oasis.opendocument.presentation"
    {
        return Some(Kind::Presentation);
    }
    if t.contains("word")
        || t == "application/msword"
        || t == "application/vnd.oasis.opendocument.text"
        || t == "application/rtf"
        || t.starts_with("text/")
    {
        return Some(Kind::Document);
    }
    None
}

#[must_use]
pub fn extension_of(name: &str) -> Option<&str> {
    let dot = name.rfind('.')?;
    if dot == 0 || dot + 1 >= name.len() {
        return None;
    }
    let ext = &name[dot + 1..];
    kind_from_extension(ext).map(|_| ext)
}

#[must_use]
pub fn extension_for(media_type: &str) -> Option<&'static str> {
    let t = media_type.split(';').next().unwrap_or_default().trim();
    Some(match t.to_ascii_lowercase().as_str() {
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        "text/markdown" | "text/x-markdown" => "md",
        "text/csv" => "csv",
        "application/json" => "json",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/heic" => "heic",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "audio/mpeg" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        _ => return None,
    })
}

fn kind_from_name(name: &str) -> Option<Kind> {
    kind_from_extension(extension_of(name)?)
}

fn kind_from_extension(ext: &str) -> Option<Kind> {
    Some(match ext.to_ascii_lowercase().as_str() {
        "pdf" => Kind::Pdf,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "heic" | "heif" | "tif" | "tiff"
        | "bmp" | "svg" => Kind::Image,
        "mp4" | "mov" | "m4v" | "webm" | "avi" | "mkv" => Kind::Video,
        "mp3" | "m4a" | "wav" | "aac" | "flac" | "ogg" | "oga" | "opus" => Kind::Audio,
        "xlsx" | "xls" | "xlsm" | "ods" | "csv" | "tsv" | "numbers" => Kind::Spreadsheet,
        "pptx" | "ppt" | "odp" | "key" => Kind::Presentation,
        "docx" | "doc" | "odt" | "rtf" | "pages" | "md" | "markdown" | "txt" | "text" | "log"
        | "json" | "xml" => Kind::Document,
        _ => return None,
    })
}

#[must_use]
pub fn kind_of(media_type: &str, title: &str) -> Kind {
    kind_from_media_type(&media_type.to_ascii_lowercase())
        .or_else(|| kind_from_name(title))
        .unwrap_or(Kind::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_type_wins_then_the_title_then_file() {
        assert_eq!(kind_of("application/pdf", "x"), Kind::Pdf);
        assert_eq!(kind_of("text/plain; charset=utf-8", "x"), Kind::Document);
        assert_eq!(
            kind_of("application/octet-stream", "Budget.XLSX"),
            Kind::Spreadsheet
        );
        assert_eq!(kind_of("application/zip", "notes"), Kind::Other);
        assert_eq!(kind_of("", ".hidden"), Kind::Other);
    }
}
