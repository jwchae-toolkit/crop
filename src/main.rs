//! Render one region of a PDF page to PNG or JPEG.
//! Resolution follows the source: the highest native ppi among raster images
//! overlapping the region, but at least MIN_DPI.
//! Uses mutool (page size, image placement) and pdftoppm (rendering).
//! Writes the output file directly; no temporary files.

use std::path::Path;
use std::process::{exit, Command};

/// 2x of the page's nominal 72 dpi; also used for regions without raster images.
const MIN_DPI: f64 = 144.0;
const JPEG_QUALITY: u32 = 85;
const USAGE: &str = "usage: tk crop <pdf> <page> <x0> <y0> <x1> <y1> <out.png|out.jpg>
  x0 y0 x1 y1: region as fractions of page width/height (0..1), origin top-left
  resolution: highest native ppi of raster images in the region, at least 144 dpi";

fn fail(msg: &str) -> ! {
    eprintln!("tk crop: {msg}");
    exit(1);
}

fn attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let start = line.find(&key)? + key.len();
    let len = line[start..].find('"')?;
    Some(&line[start..start + len])
}

fn nums(s: &str) -> Vec<f64> {
    s.split_whitespace().filter_map(|t| t.parse().ok()).collect()
}

/// Page size in pts and placed raster images as (bbox in pts, ppi).
/// mutool trace uses device space: origin top-left, 72 units per inch.
fn trace(pdf: &str, page: u32) -> ((f64, f64), Vec<([f64; 4], f64)>) {
    let out = Command::new("mutool")
        .args(["trace", pdf, &page.to_string()])
        .output()
        .unwrap_or_else(|e| fail(&format!("cannot run mutool: {e}")));
    if !out.status.success() {
        fail(&format!("mutool trace failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut size = None;
    let mut images = Vec::new();
    for line in text.lines().map(str::trim_start) {
        if line.starts_with("<page ") {
            if let [x0, y0, x1, y1] = nums(attr(line, "mediabox").unwrap_or(""))[..] {
                size = Some((x1 - x0, y1 - y0));
            }
        } else if line.starts_with("<fill_image") {
            let t = nums(attr(line, "transform").unwrap_or(""));
            let w: f64 = attr(line, "width").and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let h: f64 = attr(line, "height").and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let [a, b, c, d, e, f] = t[..] else { continue };
            let xs = [e, e + a, e + c, e + a + c];
            let ys = [f, f + b, f + d, f + b + d];
            let min = |v: [f64; 4]| v.iter().cloned().fold(f64::INFINITY, f64::min);
            let max = |v: [f64; 4]| v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let bbox = [min(xs), min(ys), max(xs), max(ys)];
            let (sx, sy) = (a.hypot(b), c.hypot(d));
            if sx > 0.0 && sy > 0.0 {
                images.push((bbox, (w / sx * 72.0).max(h / sy * 72.0)));
            }
        }
    }
    let size = size.unwrap_or_else(|| fail(&format!("page {page} not found")));
    (size, images)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 7 {
        fail(USAGE);
    }
    let pdf = &args[0];
    let page: u32 = args[1].parse().unwrap_or_else(|_| fail("page must be a positive integer"));
    let frac: Vec<f64> = args[2..6]
        .iter()
        .map(|s| s.parse().unwrap_or_else(|_| fail(&format!("not a number: {s}"))))
        .collect();
    let (x0, y0, x1, y1) = (frac[0], frac[1], frac[2], frac[3]);
    if !(0.0 <= x0 && x0 < x1 && x1 <= 1.0 && 0.0 <= y0 && y0 < y1 && y1 <= 1.0) {
        fail("region must satisfy 0 <= x0 < x1 <= 1 and 0 <= y0 < y1 <= 1");
    }

    let out = Path::new(&args[6]);
    let fmt_args: &[&str] = match out.extension().and_then(|e| e.to_str()) {
        Some("png") => &["-png"],
        Some("jpg") => &["-jpeg", "-jpegopt"],
        _ => fail("output must end with .png or .jpg"),
    };
    // pdftoppm -singlefile appends the extension itself.
    let prefix = out.with_extension("");

    let ((w_pts, h_pts), images) = trace(pdf, page);
    let region = [x0 * w_pts, y0 * h_pts, x1 * w_pts, y1 * h_pts];
    let overlaps = |b: &[f64; 4]| {
        b[0] < region[2] && region[0] < b[2] && b[1] < region[3] && region[1] < b[3]
    };
    let dpi = images
        .iter()
        .filter(|(b, _)| overlaps(b))
        .map(|&(_, ppi)| ppi)
        .fold(MIN_DPI, f64::max)
        .round();

    let scale = dpi / 72.0;
    let px = |v: f64| v.round() as i64;
    let (x, y) = (px(region[0] * scale), px(region[1] * scale));
    let (w, h) = (px((region[2] - region[0]) * scale), px((region[3] - region[1]) * scale));

    let p = page.to_string();
    let mut cmd = Command::new("pdftoppm");
    cmd.args(["-f", &p, "-l", &p, "-singlefile", "-r", &dpi.to_string()])
        .args(["-x", &x.to_string(), "-y", &y.to_string()])
        .args(["-W", &w.to_string(), "-H", &h.to_string()])
        .args(fmt_args);
    if fmt_args.len() == 2 {
        cmd.arg(format!("quality={JPEG_QUALITY}"));
    }
    cmd.arg(pdf).arg(&prefix);
    let status = cmd
        .status()
        .unwrap_or_else(|e| fail(&format!("cannot run pdftoppm: {e}")));
    if !status.success() {
        fail("pdftoppm failed");
    }
    println!("{} ({w}x{h} px, {dpi} dpi)", out.display());
}
