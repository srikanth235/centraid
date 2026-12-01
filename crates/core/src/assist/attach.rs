//! Attachment resolution: vault photos, camera-roll image bytes, vault text documents, and
//! on-device OCR lines (`AssistAttachment.ocr_lines`).
//!
//! Locker items are never attachable: only `media.asset` and `core.document` IDs are resolved.

use centraid_api_proto::core_v1 as wire;
use centraid_assist::model::VisionInput;
use centraid_vault::chat::{DocumentSource, PhotoSource};
use image::imageops::FilterType;

use crate::error::{CoreError, Result};
use crate::handle::HandleState as Handle;

/// Maximum long-edge dimension in pixels passed to the on-device vision encoder.
pub const IMAGE_MAX_EDGE: u32 = 448;

/// Maximum raw image size accepted from a shell or file (25 MiB).
pub const IMAGE_BYTES_MAX: usize = 25 * 1024 * 1024;

/// Maximum decoded pixel count (100 MP decompression-bomb guard).
const PIXELS_MAX: u64 = 100_000_000;

/// Decoded RGB image scaled to at most [`IMAGE_MAX_EDGE`] on the long edge.
#[derive(Clone)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    pub label: String,
    pub encoded_jpeg: Vec<u8>,
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageData")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Vault text document resolved for a turn.
#[derive(Debug, Clone)]
pub struct TextDoc {
    pub name: String,
    pub text: String,
}

/// Resolved attachments + OCR lines for one assistant turn.
#[derive(Default)]
pub struct ResolvedAttachments {
    pub image: Option<ImageData>,
    pub doc: Option<TextDoc>,
    pub ocr_lines: Vec<String>,
}

impl ResolvedAttachments {
    #[must_use]
    pub fn vision_input(&self) -> Option<VisionInput> {
        self.image.as_ref().map(|img| VisionInput {
            bytes: img.encoded_jpeg.clone(),
            mime: "image/jpeg".to_owned(),
        })
    }
}

/// Typed attachment refusal mapped to `wire::AssistRefusalReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentRefusal {
    Unsupported,
    Unreadable,
    TooLarge,
}

fn invalid(detail: impl Into<String>) -> CoreError {
    CoreError::InvalidRequest {
        detail: detail.into(),
    }
}

/// Decodes `bytes` as an image, applies EXIF orientation, and scales to [`IMAGE_MAX_EDGE`].
///
/// # Errors
/// Returns [`AttachmentRefusal::TooLarge`] or [`AttachmentRefusal::Unreadable`].
pub fn decode_image(
    bytes: &[u8],
    caption: &str,
) -> std::result::Result<ImageData, AttachmentRefusal> {
    if bytes.len() > IMAGE_BYTES_MAX {
        return Err(AttachmentRefusal::TooLarge);
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| AttachmentRefusal::Unreadable)?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|_| AttachmentRefusal::Unreadable)?;
    let (width, height) = image::ImageDecoder::dimensions(&decoder);
    if width == 0 || height == 0 {
        return Err(AttachmentRefusal::Unreadable);
    }
    if u64::from(width) * u64::from(height) > PIXELS_MAX {
        return Err(AttachmentRefusal::TooLarge);
    }
    let orientation = image::ImageDecoder::orientation(&mut decoder)
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut decoded =
        image::DynamicImage::from_decoder(decoder).map_err(|_| AttachmentRefusal::Unreadable)?;
    decoded.apply_orientation(orientation);
    let scaled = if decoded.width().max(decoded.height()) > IMAGE_MAX_EDGE {
        decoded.resize(IMAGE_MAX_EDGE, IMAGE_MAX_EDGE, FilterType::Triangle)
    } else {
        decoded
    };
    let rgb = scaled.to_rgb8();
    let mut encoded_jpeg = Vec::new();
    let _ = rgb.write_to(
        &mut std::io::Cursor::new(&mut encoded_jpeg),
        image::ImageFormat::Jpeg,
    );
    Ok(ImageData {
        width: rgb.width(),
        height: rgb.height(),
        rgb: rgb.into_raw(),
        label: caption.trim().to_owned(),
        encoded_jpeg,
    })
}

fn vault_photo(
    handle: &Handle,
    photo_id: &str,
) -> Result<std::result::Result<ImageData, AttachmentRefusal>> {
    let source = handle.with_vault(|vault| Ok(vault.attachment_photo(photo_id)?))?;
    Ok(match source {
        PhotoSource::Held { path, title, .. } => {
            let size = std::fs::metadata(&path).map(|meta| meta.len());
            match size {
                Err(_) => Err(AttachmentRefusal::Unreadable),
                Ok(size) if size > IMAGE_BYTES_MAX as u64 => Err(AttachmentRefusal::TooLarge),
                Ok(_) => std::fs::read(&path)
                    .map_err(|_| AttachmentRefusal::Unreadable)
                    .and_then(|bytes| decode_image(&bytes, title.as_deref().unwrap_or_default())),
            }
        }
        PhotoSource::NotAnImage => Err(AttachmentRefusal::Unsupported),
        PhotoSource::NotHeld | PhotoSource::Missing => Err(AttachmentRefusal::Unreadable),
    })
}

fn vault_doc(
    handle: &Handle,
    doc_id: &str,
) -> Result<std::result::Result<TextDoc, AttachmentRefusal>> {
    let source = handle.with_vault(|vault| Ok(vault.attachment_document(doc_id)?))?;
    Ok(match source {
        DocumentSource::Text { title, text } => Ok(TextDoc { name: title, text }),
        DocumentSource::Unsupported { .. } => Err(AttachmentRefusal::Unsupported),
        DocumentSource::TooLarge => Err(AttachmentRefusal::TooLarge),
        DocumentSource::Missing => Err(AttachmentRefusal::Unreadable),
    })
}

/// Validates attachment counts (at most one image and one document) and non-empty IDs.
///
/// # Errors
/// Returns [`CoreError::InvalidRequest`] on invalid attachment combinations.
pub fn validate(attachments: &[wire::AssistAttachment]) -> Result<()> {
    let mut images = 0;
    let mut docs = 0;
    for attachment in attachments {
        match &attachment.kind {
            Some(wire::assist_attachment::Kind::VaultPhoto(photo)) => {
                if photo.asset_id.is_empty() {
                    return Err(invalid("a vault photo names no asset"));
                }
                images += 1;
            }
            Some(wire::assist_attachment::Kind::ImageBytes(_)) => images += 1,
            Some(wire::assist_attachment::Kind::VaultDoc(doc)) => {
                if doc.doc_id.is_empty() {
                    return Err(invalid("a vault document names no document"));
                }
                docs += 1;
            }
            None => return Err(invalid("an attachment names no kind")),
        }
    }
    if images > 1 || docs > 1 {
        return Err(invalid(
            "a message takes at most one photo and one document",
        ));
    }
    Ok(())
}

/// Resolves attachments and collects all `ocr_lines` attached by the shell.
///
/// # Errors
/// Returns [`CoreError`] on malformed requests or vault read errors.
pub fn resolve(
    handle: &Handle,
    attachments: &[wire::AssistAttachment],
) -> Result<std::result::Result<ResolvedAttachments, AttachmentRefusal>> {
    validate(attachments)?;
    let mut out = ResolvedAttachments::default();
    for attachment in attachments {
        for line in &attachment.ocr_lines {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                out.ocr_lines.push(trimmed.to_owned());
            }
        }
        match &attachment.kind {
            Some(wire::assist_attachment::Kind::VaultPhoto(photo)) => {
                match vault_photo(handle, &photo.asset_id)? {
                    Ok(image) => out.image = Some(image),
                    Err(refusal) => return Ok(Err(refusal)),
                }
            }
            Some(wire::assist_attachment::Kind::ImageBytes(picked)) => {
                let mime = picked.mime.to_ascii_lowercase();
                if !mime.starts_with("image/") {
                    return Ok(Err(AttachmentRefusal::Unsupported));
                }
                match decode_image(&picked.content, &attachment.label) {
                    Ok(image) => out.image = Some(image),
                    Err(refusal) => return Ok(Err(refusal)),
                }
            }
            Some(wire::assist_attachment::Kind::VaultDoc(doc)) => {
                match vault_doc(handle, &doc.doc_id)? {
                    Ok(text) => out.doc = Some(text),
                    Err(refusal) => return Ok(Err(refusal)),
                }
            }
            None => {}
        }
    }
    Ok(Ok(out))
}

/// Whether `attachments` includes an image (vault photo or camera-roll bytes).
#[must_use]
pub fn carries_image(attachments: &[wire::AssistAttachment]) -> bool {
    attachments.iter().any(|attachment| {
        matches!(
            attachment.kind,
            Some(
                wire::assist_attachment::Kind::VaultPhoto(_)
                    | wire::assist_attachment::Kind::ImageBytes(_)
            )
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut canvas = image::RgbaImage::new(width, height);
        for (x, y, pixel) in canvas.enumerate_pixels_mut() {
            *pixel = image::Rgba([(x % 251) as u8, (y % 251) as u8, 120, 255]);
        }
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(canvas)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("fixture encodes");
        out
    }

    #[test]
    fn a_large_image_is_scaled_to_the_models_edge() {
        let decoded = decode_image(&png(2000, 1000), "A wide one").unwrap();
        assert_eq!((decoded.width, decoded.height), (448, 224));
        assert_eq!(decoded.rgb.len(), 448 * 224 * 3);
        assert_eq!(decoded.label, "A wide one");
    }

    #[test]
    fn bytes_that_are_not_an_image_are_unreadable() {
        assert_eq!(
            decode_image(b"%PDF-1.7", "").unwrap_err(),
            AttachmentRefusal::Unreadable
        );
        let huge = vec![0u8; IMAGE_BYTES_MAX + 1];
        assert_eq!(
            decode_image(&huge, "").unwrap_err(),
            AttachmentRefusal::TooLarge
        );
    }

    #[test]
    fn validate_enforces_at_most_one_image_and_one_doc() {
        use wire::assist_attachment::Kind;
        let photo = |id: &str| wire::AssistAttachment {
            kind: Some(Kind::VaultPhoto(wire::AssistVaultPhoto {
                asset_id: id.to_owned(),
            })),
            label: String::new(),
            ocr_lines: vec!["TOTAL $12.50".to_owned()],
        };
        let doc = |id: &str| wire::AssistAttachment {
            kind: Some(Kind::VaultDoc(wire::AssistVaultDoc {
                doc_id: id.to_owned(),
            })),
            label: String::new(),
            ocr_lines: Vec::new(),
        };
        assert!(validate(&[]).is_ok());
        assert!(validate(&[photo("a"), doc("d")]).is_ok());
        assert!(validate(&[photo("a"), photo("b")]).is_err());
        assert!(validate(&[doc("d"), doc("e")]).is_err());
        assert!(carries_image(&[photo("a")]));
        assert!(!carries_image(&[doc("d")]));
    }
}
