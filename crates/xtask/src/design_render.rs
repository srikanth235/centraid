//! The boards in a browser: `cargo xtask design render` draws each light board at full height to a
//! PNG, and `cargo xtask design --check --render` loads each at its own size and fails on what a
//! reader would see broken (#1214). Both drive a headless Chrome; nothing else is needed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use anyhow::{Context, Result, bail};

const MOCKUPS: &str = "design/mockups";
const OUT: &str = "target/design-render";
const CHECK_JS: &str = include_str!("design_render_check.js");
const HARNESS_JS: &str = include_str!("design_render_harness.js");
const MARK_OPEN: &str = "<pre id=\"__board_check\">";
const SCALE: u32 = 2;
const RENDER_HEIGHT: u32 = 3200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    pub name: String,
    pub w: u32,
    /// The frame's height, when the frame states one; otherwise it grows with its content.
    pub h: Option<u32>,
}

impl Board {
    fn viewport_h(&self) -> u32 {
        self.h.unwrap_or(RENDER_HEIGHT)
    }
}

/// Every light board in `boards.json`, by name, with the size its frame states.
///
/// # Errors
/// An unreadable or malformed `boards.json`, or a board whose frame states no width.
pub fn light_boards(mockups: &Path) -> Result<Vec<Board>> {
    let mut out = Vec::new();
    for entry in crate::design_boards::entries(mockups)? {
        if entry.page != "light" {
            continue;
        }
        let html = std::fs::read_to_string(mockups.join(entry.file()))
            .with_context(|| format!("reading {}", entry.file()))?;
        let (w, h) = crate::design_boards::frame_size(&html)
            .with_context(|| format!("{}: the board frame states no width", entry.file()))?;
        out.push(Board {
            name: entry.name,
            w,
            h,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn select(
    all: Vec<Board>,
    only: &[String],
    default: impl Fn(&Board) -> bool,
) -> Result<Vec<Board>> {
    if only.is_empty() {
        return Ok(all.into_iter().filter(default).collect());
    }
    let mut picked = Vec::new();
    for name in only {
        let name = name.strip_suffix(".dc.html").unwrap_or(name);
        match all.iter().find(|b| b.name == name) {
            Some(board) => picked.push(board.clone()),
            None => bail!("{name} is not a light board in boards.json"),
        }
    }
    Ok(picked)
}

/// The browser: `CENTRAID_CHROME`, then Chrome or Chromium on `PATH`, then the macOS app.
///
/// # Errors
/// None of them exists.
pub fn chrome() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("CENTRAID_CHROME") {
        return Ok(PathBuf::from(path));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        for name in [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
        ] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    let mac = PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    if mac.is_file() {
        return Ok(mac);
    }
    bail!("no Chrome or Chromium found; install one or set CENTRAID_CHROME to its binary")
}

fn file_url(path: &Path) -> String {
    format!("file://{}", path.display()).replace(' ', "%20")
}

/// A board's HTML with `<base>` pointing back at its directory, so `./tokens.css` still resolves
/// from the staged copy, `extra` just before `</head>`, and in dark `data-theme="dark"` on `<html>`.
fn staged(html: &str, dir: &Path, extra: &str, dark: bool) -> String {
    let html = if dark {
        html.replacen("<html", "<html data-theme=\"dark\"", 1)
    } else {
        html.to_owned()
    };
    let base = format!("<base href=\"{}/\">", file_url(dir));
    let html = match html.find("<head>") {
        Some(at) => format!("{}{base}{}", &html[..at + 6], &html[at + 6..]),
        None => format!("{base}{html}"),
    };
    match html.find("</head>") {
        Some(at) => format!("{}{extra}{}", &html[..at], &html[at..]),
        None => format!("{extra}{html}"),
    }
}

fn stage(dir: &Path, stage_dir: &Path, board: &Board, extra: &str, dark: bool) -> Result<PathBuf> {
    let source = dir.join(format!("{}.dc.html", board.name));
    let html = std::fs::read_to_string(&source)
        .with_context(|| format!("reading {}", source.display()))?;
    let dir = std::fs::canonicalize(dir)?;
    let out = stage_dir.join(format!("{}.html", board.name));
    std::fs::write(&out, staged(&html, &dir, extra, dark))?;
    Ok(out)
}

fn chrome_run(chrome: &Path, profile: &Path, args: &[String], page: &Path) -> Result<String> {
    chrome_run_for(chrome, profile, 5_000, args, page)
}

fn chrome_run_for(
    chrome: &Path,
    profile: &Path,
    budget_ms: u64,
    args: &[String],
    page: &Path,
) -> Result<String> {
    let output = Command::new(chrome)
        .args([
            "--headless=new",
            "--disable-gpu",
            "--hide-scrollbars",
            "--no-first-run",
            "--no-default-browser-check",
        ])
        .arg(format!("--virtual-time-budget={budget_ms}"))
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(args)
        .arg(file_url(page))
        .output()
        .with_context(|| format!("running {}", chrome.display()))?;
    let _ = std::fs::remove_dir_all(profile);
    if !output.status.success() {
        bail!(
            "Chrome exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap_or("")
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn parallel<T: Send>(boards: &[Board], work: impl Fn(&Board) -> T + Sync) -> Vec<(Board, T)> {
    let width = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let next = Mutex::new(0usize);
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..width {
            scope.spawn(|| {
                loop {
                    let index = {
                        let mut next = next.lock().expect("index lock");
                        let index = *next;
                        *next += 1;
                        index
                    };
                    let Some(board) = boards.get(index) else {
                        break;
                    };
                    let result = work(board);
                    done.lock()
                        .expect("result lock")
                        .push((index, board.clone(), result));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("result lock");
    done.sort_by_key(|(index, _, _)| *index);
    done.into_iter()
        .map(|(_, board, result)| (board, result))
        .collect()
}

/// Render boards at full height to `target/design-render/<Name>.png` (`<Name>.dark.png` in
/// dark) and return the paths. With `only` empty, every light board except the Android ones.
///
/// # Errors
/// No Chrome, an unknown name, or a board that does not render.
pub fn render(root: &Path, only: &[String], dark: bool) -> Result<Vec<PathBuf>> {
    let dir = root.join(MOCKUPS);
    let boards = select(light_boards(&dir)?, only, |b| {
        !b.name.starts_with("Android")
    })?;
    render_boards(&dir, &root.join(OUT), &boards, dark)
}

fn render_boards(dir: &Path, out: &Path, boards: &[Board], dark: bool) -> Result<Vec<PathBuf>> {
    let chrome = chrome()?;
    let stage_dir = out.join(".stage");
    std::fs::create_dir_all(&stage_dir)?;
    let results = parallel(boards, |board| -> Result<PathBuf> {
        let css = format!(
            "<style>x-dc>:is(div,main):first-of-type,body>:is(div,main):first-of-type{{height:auto!important;min-height:{}px;overflow:visible!important}}</style>",
            board.h.unwrap_or(0)
        );
        let page = stage(dir, &stage_dir, board, &css, dark)?;
        let suffix = if dark { ".dark" } else { "" };
        let png = out.join(format!("{}{suffix}.png", board.name));
        let _ = std::fs::remove_file(&png);
        chrome_run(
            &chrome,
            &stage_dir.join(format!("profile-{}", board.name)),
            &[
                format!("--force-device-scale-factor={SCALE}"),
                format!("--window-size={},{RENDER_HEIGHT}", board.w),
                format!("--screenshot={}", png.display()),
            ],
            &page,
        )?;
        let bytes =
            std::fs::read(&png).with_context(|| format!("Chrome wrote no {}", png.display()))?;
        std::fs::write(
            &png,
            trim(&bytes, board.h.unwrap_or(0) * SCALE, 16 * SCALE)?,
        )?;
        Ok(png)
    });
    let mut written = Vec::new();
    let mut failed = Vec::new();
    for (board, result) in results {
        match result {
            Ok(path) => written.push(path),
            Err(error) => failed.push(format!("{}: {error:#}", board.name)),
        }
    }
    if !failed.is_empty() {
        bail!(
            "{} board(s) did not render:\n  {}",
            failed.len(),
            failed.join("\n  ")
        );
    }
    Ok(written)
}

/// Cut the empty rows below the content of a full-height screenshot: rows the colour of the
/// bottom-centre pixel, keeping `pad` rows after the content and never less than `min` in all.
///
/// # Errors
/// Bytes that are not a PNG.
pub fn trim(png_bytes: &[u8], min: u32, pad: u32) -> Result<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().context("decoding the screenshot")?;
    let mut buf = vec![
        0;
        reader
            .output_buffer_size()
            .context("screenshot too large")?
    ];
    let info = reader
        .next_frame(&mut buf)
        .context("decoding the screenshot")?;
    let channels = info.color_type.samples();
    let stride = info.line_size;
    let (w, h) = (info.width as usize, info.height as usize);
    let at = |x: usize, y: usize| &buf[y * stride + x * channels..y * stride + (x + 1) * channels];
    let background = at(w / 2, h - 1).to_vec();
    let mut last = 0;
    for y in (0..h).rev() {
        if (0..w).any(|x| at(x, y) != background.as_slice()) {
            last = y;
            break;
        }
    }
    let keep = u32::try_from(last + 1)?
        .saturating_add(pad)
        .max(min)
        .min(info.height);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, info.width, keep);
        encoder.set_color(info.color_type);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&buf[..stride * keep as usize])?;
    }
    Ok(out)
}

/// What a board shows broken, by board name. Empty when every board passes.
///
/// # Errors
/// No Chrome, or a board the browser cannot load.
pub fn check(root: &Path) -> Result<Vec<(String, Vec<String>)>> {
    let dir = root.join(MOCKUPS);
    check_boards(&dir, &root.join(OUT), &light_boards(&dir)?)
}

/// One browser for every board: a harness page loads each staged board in an iframe of the
/// board's size, one at a time, and collects what the board's own script posts back.
fn check_boards(dir: &Path, out: &Path, boards: &[Board]) -> Result<Vec<(String, Vec<String>)>> {
    let chrome = chrome()?;
    let stage_dir = out.join(".check");
    std::fs::create_dir_all(&stage_dir)?;
    let script = format!("<script>{CHECK_JS}</script>");
    let mut list = Vec::new();
    for board in boards {
        let page = stage(dir, &stage_dir, board, &script, false)?;
        list.push(serde_json::json!({"name": board.name, "w": board.w, "h": board.viewport_h(), "url": file_url(&page)}));
    }
    let list = serde_json::to_string(&list)?.replace("</", "<\\/");
    let harness = stage_dir.join("harness.html");
    std::fs::write(
        &harness,
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"></head><body style=\"margin:0\"><script type=\"application/json\" id=\"boards\">{list}</script><script>{HARNESS_JS}</script></body></html>"
        ),
    )?;
    let w = boards.iter().map(|b| b.w).max().unwrap_or(390);
    let h = boards.iter().map(Board::viewport_h).max().unwrap_or(844);
    let budget = 30_000
        * u64::try_from(boards.len())
            .unwrap_or(u64::MAX / 30_000)
            .max(1);
    let dom = chrome_run_for(
        &chrome,
        &stage_dir.join("profile"),
        budget,
        &[format!("--window-size={w},{h}"), "--dump-dom".to_owned()],
        &harness,
    )?;
    let verdicts = verdicts(&dom)?;
    let mut failing = Vec::new();
    for board in boards {
        let findings = verdicts
            .get(&board.name)
            .cloned()
            .unwrap_or_else(|| vec!["the harness returned no verdict".to_owned()]);
        if !findings.is_empty() {
            failing.push((board.name.clone(), findings));
        }
    }
    Ok(failing)
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Each board's findings, from the verdicts the harness wrote into the dumped DOM.
fn verdicts(dom: &str) -> Result<std::collections::BTreeMap<String, Vec<String>>> {
    let start = dom
        .find(MARK_OPEN)
        .context("the harness wrote no verdicts")?
        + MARK_OPEN.len();
    let end = dom[start..]
        .find("</pre>")
        .context("unterminated verdicts")?
        + start;
    let parsed: serde_json::Value = serde_json::from_str(&unescape(&dom[start..end]))?;
    let mut out = std::collections::BTreeMap::new();
    for (name, verdict) in parsed.as_object().context("verdicts are not a table")? {
        let mut findings: Vec<String> = verdict["findings"]
            .as_array()
            .context("a verdict without findings")?
            .iter()
            .filter_map(|f| f.as_str().map(str::to_owned))
            .collect();
        if verdict["font"] == false {
            findings.insert(
                0,
                format!(
                    "{} did not load, so text was measured in a fallback face",
                    verdict
                        .get("fontFamily")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Geist")
                ),
            );
        }
        out.insert(name.clone(), findings);
    }
    Ok(out)
}

/// `cargo xtask design --check --render`: one line per failing board, or `Ok`.
///
/// # Errors
/// The failures, listed.
pub fn run_check(root: &Path) -> Result<()> {
    let failing = check(root)?;
    if failing.is_empty() {
        return Ok(());
    }
    bail!("{}", report(&failing))
}

/// The failures as the gate and the command print them.
pub fn report(failing: &[(String, Vec<String>)]) -> String {
    let mut text = format!("{} board(s) render broken:", failing.len());
    for (name, findings) in failing {
        for finding in findings {
            text.push_str(&format!("\n  {name}: {finding}"));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_of(w: u32, rows: &[[u8; 3]]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, w, u32::try_from(rows.len()).unwrap());
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let data: Vec<u8> = rows.iter().flat_map(|row| row.repeat(w as usize)).collect();
        writer.write_image_data(&data).unwrap();
        drop(writer);
        out
    }

    fn height(png_bytes: &[u8]) -> u32 {
        png::Decoder::new(std::io::Cursor::new(png_bytes))
            .read_info()
            .unwrap()
            .info()
            .height
    }

    #[test]
    fn trimming_keeps_the_content_and_a_pad_below_it() {
        let mut rows = vec![[0, 0, 0]; 10];
        rows.extend(vec![[255, 255, 255]; 90]);
        assert_eq!(height(&trim(&png_of(4, &rows), 0, 5).unwrap()), 15);
        assert_eq!(height(&trim(&png_of(4, &rows), 40, 5).unwrap()), 40);
        assert_eq!(height(&trim(&png_of(4, &rows), 0, 500).unwrap()), 100);
    }

    #[test]
    fn a_staged_board_points_back_at_its_directory() {
        let html = "<html><head><link href=\"./tokens.css\"></head><body></body></html>";
        let staged = staged(html, Path::new("/a b/mockups"), "<style>x</style>", false);
        assert!(
            staged.contains("<head><base href=\"file:///a%20b/mockups/\">"),
            "{staged}"
        );
        assert!(staged.contains("<style>x</style></head>"), "{staged}");
        assert!(!staged.contains("data-theme"), "{staged}");
        let dark = super::staged(html, Path::new("/m"), "", true);
        assert!(
            dark.starts_with("<html data-theme=\"dark\"><head>"),
            "{dark}"
        );
    }

    #[test]
    fn the_verdict_is_read_back_from_the_dumped_dom() {
        let dom = "<body><pre id=\"__board_check\">{\"A\":{\"findings\":[\"text is clipped by its box: &lt;div&gt; \\\"A &amp; B\\\"\"],\"font\":true},\"B\":{\"findings\":[],\"font\":false}}</pre></body>";
        let read = verdicts(dom).unwrap();
        assert_eq!(read["A"], ["text is clipped by its box: <div> \"A & B\""]);
        assert!(read["B"][0].starts_with("Geist did not load"));
        assert!(verdicts("<body></body>").is_err());
    }

    #[test]
    fn only_names_light_boards() {
        let all = vec![
            Board {
                name: "A".into(),
                w: 390,
                h: Some(844),
            },
            Board {
                name: "AndroidA".into(),
                w: 412,
                h: Some(915),
            },
        ];
        let default = select(all.clone(), &[], |b| !b.name.starts_with("Android")).unwrap();
        assert_eq!(default.len(), 1);
        assert_eq!(
            select(all.clone(), &["AndroidA.dc.html".into()], |_| true).unwrap()[0].name,
            "AndroidA"
        );
        assert!(select(all, &["Nope".into()], |_| true).is_err());
    }

    const FRAME: &str = "width: 390px; height: 844px; position: relative; overflow: hidden; font-family: Geist, system-ui, sans-serif;";

    fn fixture(dir: &Path, name: &str, body: &str) -> Board {
        std::fs::write(
            dir.join(format!("{name}.dc.html")),
            format!("<!doctype html><html><head><style>body{{margin:0}}</style></head><body><x-dc><div style=\"{FRAME}\">{body}</div></x-dc></body></html>"),
        )
        .unwrap();
        Board {
            name: name.to_owned(),
            w: 390,
            h: Some(844),
        }
    }

    const BAND: &str = "<div style=\"position: absolute; left: 16px; right: 16px; bottom: 8px; display: flex; gap: 8px;\"><button aria-label=\"Home\" style=\"width: 56px; height: 56px;\">H</button><button aria-label=\"Search\" style=\"width: 56px; height: 56px;\">S</button></div>";

    #[test]
    fn a_board_without_text_loads_its_font_before_the_verdict() {
        if chrome().is_err() {
            eprintln!("no Chrome: the font loading is not exercised here");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let font = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../design/fonts/instrument-sans-latin-400-normal.woff2");
        std::fs::copy(font, dir.join("font.woff2")).unwrap();
        let board = fixture(
            dir,
            "NoText",
            "<style>@font-face{font-family:Geist;src:url(font.woff2)}</style>",
        );
        let failing = check_boards(dir, &dir.join("out"), &[board]).unwrap();
        assert!(failing.is_empty(), "{failing:?}");
    }

    /// The rules against one clean board and one board breaking each. They need a browser, so on
    /// a machine without one they say so and pass; the gate's `design-render` step has none to miss.
    #[test]
    fn each_rule_fires_on_its_own_fixture_and_not_on_a_clean_board() {
        if chrome().is_err() {
            eprintln!("no Chrome: the render rules are not exercised here");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let header = "<div style=\"display: flex; padding: 56px 20px 8px;\"><h1 style=\"margin: 0; flex: 1; font-size: 34px;\">Today</h1><a aria-label=\"Back\" style=\"width: 44px; height: 44px; display: block;\">&lt;</a></div>";
        let boards = vec![
            fixture(
                dir,
                "Clean",
                &format!("{header}<p style=\"padding: 0 20px;\">A short line.</p>{BAND}"),
            ),
            fixture(
                dir,
                "Overlap",
                &format!(
                    "<div style=\"padding: 56px 20px 8px; position: relative;\"><h1 style=\"margin: 0; font-size: 34px;\">Today and tomorrow</h1><a aria-label=\"Back\" style=\"position: absolute; left: 40px; top: 56px; width: 44px; height: 44px; display: block;\">&lt;</a></div>{BAND}"
                ),
            ),
            fixture(
                dir,
                "Sheet",
                &format!(
                    "{header}<div role=\"dialog\" style=\"position: absolute; left: 0; right: 0; bottom: -80px; height: 300px;\">Sheet</div>{BAND}"
                ),
            ),
            fixture(
                dir,
                "Clipped",
                &format!(
                    "{header}<div style=\"width: 60px; overflow: hidden; white-space: nowrap;\">A label far too long for its box</div>{BAND}"
                ),
            ),
            fixture(
                dir,
                "BandHigh",
                &format!("{header}{}", BAND.replace("bottom: 8px", "bottom: 200px")),
            ),
        ];
        let failing = check_boards(dir, &dir.join("out"), &boards).unwrap();
        let named = |name: &str| {
            failing
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, f)| f.join("\n"))
                .unwrap_or_default()
        };
        assert!(
            named("Clean").is_empty() || named("Clean").starts_with("Geist"),
            "{failing:?}"
        );
        assert!(
            named("Overlap").contains("header controls overlap"),
            "{failing:?}"
        );
        assert!(
            named("Sheet").contains("leaves the board frame (bottom by 80px)"),
            "{failing:?}"
        );
        assert!(
            named("Clipped").contains("text is clipped by its box"),
            "{failing:?}"
        );
        assert!(
            named("BandHigh").contains("band is not at the foot"),
            "{failing:?}"
        );
    }
}
