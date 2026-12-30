//! Vision integration test against a real GGUF + mmproj (`CENTRAID_ASSIST_MODEL` + `CENTRAID_ASSIST_PROJECTOR`).

use std::path::PathBuf;

use centraid_assist::model::{BundlePaths, CancelFlag, GenerateRequest, LoraMode, VisionInput};
use centraid_assist_llama::generate::MEDIA_MARKER;
use centraid_assist_llama::{Config, LlamaLoader};

#[test]
#[ignore = "needs CENTRAID_ASSIST_MODEL and CENTRAID_ASSIST_PROJECTOR"]
fn vision_bundle_loads_and_describes_image() {
    let base_path = std::env::var_os("CENTRAID_ASSIST_MODEL")
        .map(PathBuf::from)
        .expect("set the model path for this ignored test");
    let mmproj_path = std::env::var_os("CENTRAID_ASSIST_PROJECTOR")
        .map(PathBuf::from)
        .expect("set the projector path for this ignored test");
    let paths = BundlePaths {
        base_path,
        mmproj_path: Some(mmproj_path),
        adapter_path: None,
        kv_cache_dir: None,
    };
    let host = centraid_assist::host::ModelHost::new(Box::new(LlamaLoader::new(Config {
        logs: true,
        ..Config::default()
    })));
    let model = host
        .load_verified(paths.clone())
        .expect("tool and two pixel-dependent answers pass");
    assert!(std::sync::Arc::ptr_eq(
        &model,
        &host.load_verified(paths).unwrap()
    ));
    assert!(model.has_vision());

    let mut png = Vec::new();
    let img = image::RgbImage::from_pixel(64, 64, image::Rgb([220, 30, 30]));
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encodes png");

    let req = GenerateRequest {
        static_prefix: String::new(),
        dynamic_prompt: format!(
            "<|im_start|>user\n{MEDIA_MARKER}What color is this?<|im_end|>\n<|im_start|>assistant\n"
        ),
        prompt_head: 0,
        gbnf_grammar: None,
        lora_mode: LoraMode::Off,
        kv_cartridge: None,
        vision: Some(VisionInput {
            bytes: png,
            mime: "image/png".to_owned(),
        }),
        max_tokens: 16,
        stop: vec!["<|im_end|>".to_owned()],
        cancel: CancelFlag::new(),
    };
    let out = model.generate(&req, &mut |_| {}).expect("generates");
    assert!(!out.text.trim().is_empty());
}
