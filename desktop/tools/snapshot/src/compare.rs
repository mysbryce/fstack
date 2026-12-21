//! `snapshot compare` and `snapshot crop`: what the parity script does with a PNG from the page and one from the app.

use image::{Rgba, RgbaImage};
use std::path::Path;
use std::process::ExitCode;

/// A channel may differ by this much before a pixel counts: antialiasing and font hinting move edges by a shade.
const TOLERANCE: u8 = 24;

fn open(path: &str) -> Result<RgbaImage, String> {
    image::open(path)
        .map(|i| i.to_rgba8())
        .map_err(|err| format!("{path}: {err}"))
}

fn pixel(image: &RgbaImage, x: u32, y: u32) -> Rgba<u8> {
    if x < image.width() && y < image.height() {
        *image.get_pixel(x, y)
    } else {
        Rgba([255, 0, 255, 255])
    }
}

/// The page, the app and their difference side by side, with 8px between. Prints the share of pixels that differ.
pub fn run(args: &[String]) -> ExitCode {
    let [page, app, out] = args else {
        eprintln!("usage: snapshot compare <page.png> <app.png> <out.png>");
        return ExitCode::from(2);
    };
    match compare(page, app, out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn compare(page: &str, app: &str, out: &str) -> Result<(), String> {
    let (page, app) = (open(page)?, open(app)?);
    let (w, h) = (page.width().max(app.width()), page.height().max(app.height()));
    let gap = 8;
    let mut sheet = RgbaImage::from_pixel(w * 3 + gap * 2, h, Rgba([128, 128, 128, 255]));
    let mut differing = 0u64;
    // Per row: the span of differing pixels and how many, to say where the differences are.
    let mut spans: Vec<Option<(u32, u32, u32)>> = vec![None; h as usize];
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (pixel(&page, x, y), pixel(&app, x, y));
            sheet.put_pixel(x, y, a);
            sheet.put_pixel(w + gap + x, y, b);
            let off = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0) > TOLERANCE;
            differing += u64::from(off);
            if off {
                let span = spans[y as usize].get_or_insert((x, x, 0));
                *span = (span.0.min(x), span.1.max(x), span.2 + 1);
            }
            // The difference is the page, faded, with the pixels that differ in red.
            let faded = Rgba([a[0] / 4 + 190, a[1] / 4 + 190, a[2] / 4 + 190, 255]);
            sheet.put_pixel((w + gap) * 2 + x, y, if off { Rgba([255, 0, 0, 255]) } else { faded });
        }
    }
    sheet.save(Path::new(out)).map_err(|err| format!("{out}: {err}"))?;
    let share = differing as f64 * 100. / f64::from(w * h);
    let size = if page.dimensions() == app.dimensions() {
        String::new()
    } else {
        format!(
            " (sizes differ: page {:?}, app {:?})",
            page.dimensions(),
            app.dimensions()
        )
    };
    println!("{share:.2}% of pixels differ{size}");
    for band in bands(&spans) {
        println!("  y {}-{}  x {}-{}  {} px", band.0, band.1, band.2, band.3, band.4);
    }
    Ok(())
}

/// Runs of rows with differences (a gap of up to 3 rows stays in the run): top, bottom, left, right and count.
fn bands(spans: &[Option<(u32, u32, u32)>]) -> Vec<(u32, u32, u32, u32, u32)> {
    let mut out: Vec<(u32, u32, u32, u32, u32)> = Vec::new();
    for (y, span) in spans.iter().enumerate() {
        let Some((l, r, n)) = *span else { continue };
        let y = y as u32;
        match out.last_mut() {
            Some(band) if y <= band.1 + 4 => {
                *band = (band.0, y, band.2.min(l), band.3.max(r), band.4 + n);
            }
            _ => out.push((y, y, l, r, n)),
        }
    }
    out.retain(|band| band.4 >= 12);
    out
}

/// A part of a PNG, enlarged by `zoom` (nearest neighbour), for looking at a few pixels.
pub fn crop(args: &[String]) -> ExitCode {
    let numbers: Vec<u32> = args.iter().skip(2).filter_map(|a| a.parse().ok()).collect();
    let ([input, out, ..], [x, y, w, h, rest @ ..]) = (args, numbers.as_slice()) else {
        eprintln!("usage: snapshot crop <in.png> <out.png> <x> <y> <w> <h> [zoom]");
        return ExitCode::from(2);
    };
    let zoom = rest.first().copied().unwrap_or(1).max(1);
    let result = open(input).and_then(|image| {
        let mut part = RgbaImage::new(w * zoom, h * zoom);
        for (px, py, target) in part.enumerate_pixels_mut() {
            *target = pixel(&image, x + px / zoom, y + py / zoom);
        }
        part.save(Path::new(out)).map_err(|err| format!("{out}: {err}"))
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Where the ink is in a box: the first and last row and column whose pixel differs from the box's corner. For checking
/// that a line of text sits on the same rows in the page's picture and the app's.
pub fn ink(args: &[String]) -> ExitCode {
    let numbers: Vec<u32> = args.iter().skip(1).filter_map(|a| a.parse().ok()).collect();
    let ([input, ..], [x, y, w, h]) = (args, numbers.as_slice()) else {
        eprintln!("usage: snapshot ink <in.png> <x> <y> <w> <h>");
        return ExitCode::from(2);
    };
    let image = match open(input) {
        Ok(image) => image,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    let ground = pixel(&image, *x, *y);
    let (mut top, mut bottom, mut left, mut right) = (u32::MAX, 0, u32::MAX, 0);
    for py in *y..y + h {
        for px in *x..x + w {
            let p = pixel(&image, px, py);
            if (0..3).map(|c| p[c].abs_diff(ground[c])).max().unwrap_or(0) > TOLERANCE {
                (top, bottom) = (top.min(py), bottom.max(py));
                (left, right) = (left.min(px), right.max(px));
            }
        }
    }
    println!("ink rows {top}-{bottom}, columns {left}-{right}");
    ExitCode::SUCCESS
}

/// The rows where a column of pixels changes colour, which is where the edges of boxes and lines of text are: for checking
/// that boxes are as tall and as far down in the page's picture as in the app's. With `row` as the last word the numbers are
/// a row and a span of columns, and it lists the columns where that row changes colour: for the sides of a box.
pub fn edges(args: &[String]) -> ExitCode {
    let numbers: Vec<u32> = args.iter().skip(1).filter_map(|a| a.parse().ok()).collect();
    let ([input, ..], [x, y0, y1]) = (args, numbers.as_slice()) else {
        eprintln!("usage: snapshot edges <in.png> <x> <y0> <y1> | snapshot edges <in.png> <y> <x0> <x1> row");
        return ExitCode::from(2);
    };
    let across = args.last().is_some_and(|a| a == "row");
    let image = match open(input) {
        Ok(image) => image,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    let mut rows = Vec::new();
    for y in *y0 + 1..*y1 {
        let (a, b) = if across {
            (pixel(&image, y - 1, *x), pixel(&image, y, *x))
        } else {
            (pixel(&image, *x, y - 1), pixel(&image, *x, y))
        };
        if (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0) > 6 {
            rows.push(y.to_string());
        }
    }
    println!("{}", rows.join(" "));
    ExitCode::SUCCESS
}
