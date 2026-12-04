//! What a photo's file says about itself, read from its stored bag (`photo.exif`): the camera, the
//! lens and the exposure row. A key the file did not carry draws nothing.

use serde_json::Value;

use super::EN;
use crate::strings::{fill, photos as words};

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Camera {
    pub file_name: String,
    pub model: String,
    pub lens: String,
    pub exposure: Vec<String>,
}

fn trimmed(number: f64, places: usize) -> String {
    let text = format!("{number:.places$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

fn text(bag: &Value, key: &str) -> String {
    bag.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

fn number(bag: &Value, key: &str) -> Option<f64> {
    bag.get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn signed(bag: &Value, key: &str) -> Option<f64> {
    bag.get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

fn shutter(seconds: f64) -> String {
    if seconds < 1.0 {
        let denominator = (1.0 / seconds).round().max(1.0);
        fill(&words::chip_shutter(EN), &[("n", &trimmed(denominator, 0))])
    } else {
        fill(
            &words::chip_shutter_long(EN),
            &[("s", &trimmed(seconds, 1))],
        )
    }
}

pub(super) fn read(exif: Option<&str>) -> Camera {
    let Some(bag) = exif.and_then(|raw| serde_json::from_str::<Value>(raw).ok()) else {
        return Camera::default();
    };
    let model = [text(&bag, "model"), text(&bag, "make")]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    let mut exposure = Vec::new();
    if let Some(iso) = number(&bag, "iso") {
        exposure.push(fill(&words::chip_iso(EN), &[("n", &trimmed(iso, 0))]));
    }
    if let Some(mm) = number(&bag, "focal_length_mm") {
        exposure.push(fill(&words::chip_focal(EN), &[("mm", &trimmed(mm, 1))]));
    }
    if let Some(ev) = signed(&bag, "exposure_bias_ev") {
        exposure.push(fill(&words::chip_ev(EN), &[("n", &trimmed(ev, 1))]));
    }
    if let Some(f) = number(&bag, "f_number") {
        exposure.push(fill(&words::chip_aperture(EN), &[("f", &trimmed(f, 1))]));
    }
    if let Some(seconds) = number(&bag, "exposure_s") {
        exposure.push(shutter(seconds));
    }
    Camera {
        file_name: text(&bag, "file_name"),
        model,
        lens: text(&bag, "lens"),
        exposure,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bag_becomes_the_camera_line_and_the_exposure_row() {
        let camera = read(Some(
            r#"{"model":"iPhone 16 Pro","lens":"Main camera","focal_length_mm":24,"f_number":1.8,"exposure_s":0.008333,"iso":64,"exposure_bias_ev":-0.3,"file_name":"IMG_4821.HEIC"}"#,
        ));
        assert_eq!(camera.model, "iPhone 16 Pro");
        assert_eq!(camera.lens, "Main camera");
        assert_eq!(camera.file_name, "IMG_4821.HEIC");
        assert_eq!(
            camera.exposure,
            ["ISO 64", "24 mm", "-0.3 ev", "ƒ/1.8", "1/120 s"]
        );
    }

    #[test]
    fn a_long_exposure_reads_in_seconds_and_a_missing_key_draws_nothing() {
        let camera = read(Some(r#"{"make":"Acme","exposure_s":2.5}"#));
        assert_eq!(camera.model, "Acme");
        assert_eq!(camera.exposure, ["2.5 s"]);
        assert_eq!(read(None), Camera::default());
        assert_eq!(read(Some("not json")), Camera::default());
    }
}
