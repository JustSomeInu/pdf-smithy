//! Photos and scans as PDF pages.
//!
//! A picture becomes a one-page PDF the moment it is opened, so everything else works on it as
//! on any other page. JPEG data is taken over as it is, without the segments that can hold
//! private details (EXIF with GPS, XMP, IPTC, comments, embedded previews and whatever follows
//! the picture in the file). Other pictures are stored losslessly.

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use lopdf::{dictionary, Document, Object, Stream};
use serde::{Deserialize, Serialize};

use super::compressor::encode_flate;

/// Extensions of the pictures that can become pages.
pub const EXTENSIONS: &[&str] = &["jpg", "jpeg", "png"];

const MAX_PIXELS: u64 = 200_000_000;
const A4: (f32, f32) = (595.28, 841.89);
const LETTER: (f32, f32) = (612.0, 792.0);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PageSize {
    #[default]
    A4,
    Letter,
    /// The page is as large as the picture.
    Fit,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureLayout {
    pub page: PageSize,
    /// Free space around the picture on A4 and Letter.
    pub margin_mm: f32,
}

impl Default for PictureLayout {
    fn default() -> Self {
        PictureLayout { page: PageSize::A4, margin_mm: 10.0 }
    }
}

/// What the picture itself stores, before it is turned upright.
struct Stored {
    width: u32,
    height: u32,
    channels: u8,
    data: Vec<u8>,
    filter: &'static str,
    icc: Option<Vec<u8>>,
    orientation: Orientation,
    /// Pixels per inch, if the file says so.
    dpi: Option<f32>,
}

/// Whether a file is a picture by its content. Names can be wrong.
pub fn is_picture(bytes: &[u8]) -> bool {
    matches!(image::guess_format(bytes), Ok(ImageFormat::Jpeg | ImageFormat::Png))
}

/// A one-page PDF that shows the picture upright.
pub fn to_pdf(bytes: &[u8], layout: PictureLayout) -> Result<Document, String> {
    let pic = read(bytes)?;
    let turned = swaps_sides(pic.orientation);
    let (w, h) = if turned { (pic.height as f32, pic.width as f32) } else { (pic.width as f32, pic.height as f32) };
    let (page, at) = place(w, h, pic.dpi, layout);

    let mut doc = Document::with_version("1.7");
    let color = |n: u8| if n == 1 { "DeviceGray" } else { "DeviceRGB" };
    let space: Object = match &pic.icc {
        Some(icc) => {
            let mut s = Stream::new(dictionary! { "N" => pic.channels as i64, "Alternate" => color(pic.channels), "Filter" => "FlateDecode" }, encode_flate(icc));
            s.allows_compression = false;
            let id = doc.add_object(s);
            vec!["ICCBased".into(), id.into()].into()
        }
        None => color(pic.channels).into(),
    };
    let mut stream = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => pic.width as i64, "Height" => pic.height as i64,
            "ColorSpace" => space, "BitsPerComponent" => 8, "Filter" => pic.filter,
        },
        pic.data,
    );
    stream.allows_compression = false;
    let image = doc.add_object(stream);
    let m = matrix(pic.orientation, at);
    let content = format!("q {:.4} {:.4} {:.4} {:.4} {:.4} {:.4} cm /Im1 Do Q\n", m[0], m[1], m[2], m[3], m[4], m[5]);
    let content = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
    let pages = doc.new_object_id();
    let kid = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), page.0.into(), page.1.into()],
        "Resources" => dictionary! { "XObject" => dictionary! { "Im1" => image } },
    });
    doc.objects.insert(pages, dictionary! { "Type" => "Pages", "Kids" => vec![kid.into()], "Count" => 1 }.into());
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", catalog);
    Ok(doc)
}

/// Page size and the picture's place on it (x, y, w, h) in points, for a picture of `w`×`h`
/// upright pixels.
fn place(w: f32, h: f32, dpi: Option<f32>, layout: PictureLayout) -> ((f32, f32), [f32; 4]) {
    let sheet = match layout.page {
        PageSize::A4 => A4,
        PageSize::Letter => LETTER,
        PageSize::Fit => {
            // Cameras write made-up densities, so only believable paper sizes are taken over.
            let real = dpi.map(|d| 72.0 / d).filter(|k| (140.0..1200.0).contains(&(w.max(h) * k)));
            let k = real.unwrap_or(A4.1 / w.max(h));
            let page = ((w * k).max(3.0), (h * k).max(3.0));
            return (page, [0.0, 0.0, page.0, page.1]);
        }
    };
    let page = if w > h { (sheet.1, sheet.0) } else { sheet };
    let margin = (layout.margin_mm.clamp(0.0, 80.0)) * 72.0 / 25.4;
    let (free_w, free_h) = (page.0 - 2.0 * margin, page.1 - 2.0 * margin);
    let k = (free_w / w).min(free_h / h);
    let (pw, ph) = (w * k, h * k);
    (page, [(page.0 - pw) / 2.0, (page.1 - ph) / 2.0, pw, ph])
}

fn swaps_sides(o: Orientation) -> bool {
    matches!(o, Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH)
}

/// Places the stored picture (a unit square, y up) turned upright into the box `x, y, w, h`.
fn matrix(o: Orientation, [x, y, w, h]: [f32; 4]) -> [f32; 6] {
    match o {
        Orientation::NoTransforms => [w, 0.0, 0.0, h, x, y],
        Orientation::Rotate90 => [0.0, -h, w, 0.0, x, y + h],
        Orientation::Rotate180 => [-w, 0.0, 0.0, -h, x + w, y + h],
        Orientation::Rotate270 => [0.0, h, -w, 0.0, x + w, y],
        Orientation::FlipHorizontal => [-w, 0.0, 0.0, h, x + w, y],
        Orientation::FlipVertical => [w, 0.0, 0.0, -h, x, y + h],
        Orientation::Rotate90FlipH => [0.0, -h, -w, 0.0, x + w, y + h],
        Orientation::Rotate270FlipH => [0.0, h, w, 0.0, x, y],
    }
}

fn read(bytes: &[u8]) -> Result<Stored, String> {
    let broken = |e: image::ImageError| format!("Not a readable picture: {e}");
    let reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(broken)?;
    let (width, height) = decoder.dimensions();
    if width as u64 * height as u64 > MAX_PIXELS {
        return Err("This picture is too large (over 200 megapixels)".into());
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten();
    let fitting = |icc: Option<Vec<u8>>, channels: u8| icc.filter(|p| p.get(16..20) == Some(if channels == 1 { b"GRAY" } else { b"RGB " }));

    if format == Some(ImageFormat::Jpeg) {
        if let Some(jpeg) = clean_jpeg(bytes) {
            return Ok(Stored { width, height, channels: jpeg.channels, data: jpeg.data, filter: "DCTDecode", icc: fitting(icc, jpeg.channels), orientation, dpi: jpeg.dpi });
        }
    }
    let dpi = png_dpi(bytes);
    let img = DynamicImage::from_decoder(decoder).map_err(broken)?;
    let (channels, pixels) = flatten(&img);
    Ok(Stored { width, height, channels, data: encode_flate(&pixels), filter: "FlateDecode", icc: fitting(icc, channels), orientation, dpi })
}

/// 8-bit grey or RGB pixels, with anything transparent on white.
fn flatten(img: &DynamicImage) -> (u8, Vec<u8>) {
    let white = |c: u8, a: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
    match (img.color().has_color(), img.color().has_alpha()) {
        (false, false) => (1, img.to_luma8().into_raw()),
        (false, true) => (1, img.to_luma_alpha8().pixels().map(|p| white(p[0], p[1])).collect()),
        (true, false) => (3, img.to_rgb8().into_raw()),
        (true, true) => (3, img.to_rgba8().pixels().flat_map(|p| [0, 1, 2].map(|i| white(p[i], p[3]))).collect()),
    }
}

struct CleanJpeg {
    data: Vec<u8>,
    channels: u8,
    dpi: Option<f32>,
}

/// The picture data of a JPEG that a PDF can hold as it is, without any metadata. `None` for
/// kinds of JPEG that have to be converted (CMYK, 12 bit, lossless).
fn clean_jpeg(bytes: &[u8]) -> Option<CleanJpeg> {
    let mut out = vec![0xFF, 0xD8];
    let (mut channels, mut dpi, mut scans) = (0, None, 0);
    let mut i = 2;
    loop {
        if *bytes.get(i)? != 0xFF {
            return None;
        }
        while *bytes.get(i)? == 0xFF {
            i += 1;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([*bytes.get(i)?, *bytes.get(i + 1)?]) as usize;
        let body = bytes.get(i + 2..i + len.max(2))?;
        i += len.max(2);
        let mut keep = |body: &[u8]| {
            out.extend([0xFF, marker]);
            out.extend((body.len() as u16 + 2).to_be_bytes());
            out.extend(body);
        };
        match marker {
            0xE0 if body.starts_with(b"JFIF\0") && body.len() >= 14 => {
                let x = u16::from_be_bytes([body[8], body[9]]) as f32;
                dpi = match body[7] {
                    1 if x > 1.0 => Some(x),
                    2 if x > 1.0 => Some(x * 2.54),
                    _ => None,
                };
                // Without the preview picture that may follow.
                let mut jfif = body[..14].to_vec();
                jfif[12..].fill(0);
                keep(&jfif);
            }
            // Says how the colours are stored.
            0xEE if body.starts_with(b"Adobe") => keep(body),
            0xE0..=0xEF | 0xFE => {}
            0xC0..=0xC2 => {
                channels = *body.get(5)?;
                if body[0] != 8 || !matches!(channels, 1 | 3) {
                    return None;
                }
                keep(body);
            }
            0xC4 | 0xDB | 0xDD | 0xDC => keep(body),
            0xDA => {
                keep(body);
                let start = i;
                // Picture data goes on until a marker that is neither a restart nor a stuffed zero.
                loop {
                    match (bytes.get(i), bytes.get(i + 1)) {
                        (Some(0xFF), Some(0x00 | 0xD0..=0xD7)) => i += 2,
                        (Some(0xFF), Some(0xFF)) => i += 1,
                        (Some(0xFF), Some(_)) => break,
                        (Some(_), _) => i += 1,
                        // Cut off: what is there is shown by viewers all the same.
                        (None, _) => break,
                    }
                }
                out.extend(&bytes[start..i]);
                scans += 1;
                if i >= bytes.len() {
                    break;
                }
            }
            _ => return None,
        }
    }
    out.extend([0xFF, 0xD9]);
    (channels > 0 && scans > 0).then_some(CleanJpeg { data: out, channels, dpi })
}

/// A PNG that knows its resolution, so it prints in the size of the page.
pub fn write_png(img: &DynamicImage, dpi: u32) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).map_err(|e| e.to_string())?;
    let mut out = out.into_inner();
    let mut chunk = b"pHYs".to_vec();
    let per_metre = (dpi as f32 / 0.0254).round() as u32;
    chunk.extend(per_metre.to_be_bytes());
    chunk.extend(per_metre.to_be_bytes());
    chunk.push(1);
    let mut crc = flate2::Crc::new();
    crc.update(&chunk);
    chunk.extend(crc.sum().to_be_bytes());
    // Right behind the signature and the header chunk.
    out.splice(33..33, 9u32.to_be_bytes().into_iter().chain(chunk));
    Ok(out)
}

pub fn write_jpeg(img: &DynamicImage, quality: u8, dpi: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    encoder.set_pixel_density(image::codecs::jpeg::PixelDensity::dpi(dpi.min(u16::MAX as u32) as u16));
    encoder.encode_image(img).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Density from the `pHYs` chunk.
fn png_dpi(bytes: &[u8]) -> Option<f32> {
    let mut i = 8;
    loop {
        let len = u32::from_be_bytes(bytes.get(i..i + 4)?.try_into().ok()?) as usize;
        let body = bytes.get(i + 8..(i + 8).checked_add(len)?)?;
        match &bytes[i + 4..i + 8] {
            b"pHYs" if len == 9 && body[8] == 1 => return Some(u32::from_be_bytes(body[..4].try_into().ok()?) as f32 * 0.0254).filter(|d| *d > 1.0),
            b"IDAT" | b"IEND" => return None,
            _ => i += 12 + len,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::pdf::{compressor, content};
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    /// Red top left, green top right, blue bottom left, white bottom right.
    fn corners(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| match (x < w / 2, y < h / 2) {
            (true, true) => Rgb([220, 20, 20]),
            (false, true) => Rgb([20, 200, 20]),
            (true, false) => Rgb([20, 20, 220]),
            _ => Rgb([250, 250, 250]),
        })
    }

    fn png(img: DynamicImage) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
        [&[0xFF, marker][..], &(body.len() as u16 + 2).to_be_bytes(), body].concat()
    }

    /// A JPEG with orientation, a GPS note, XMP, a comment and a trailer behind the picture.
    pub fn photo(w: u32, h: u32, orientation: u8) -> Vec<u8> {
        let mut plain = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(corners(w, h)).write_to(&mut plain, ImageFormat::Jpeg).unwrap();
        let plain = plain.into_inner();
        let mut exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        exif.extend([orientation, 0, 0, 0, 0, 0, 0]);
        exif.extend(b"GPS 48.2082 16.3738");
        [
            &plain[..2],
            &segment(0xE1, &exif),
            &segment(0xE1, b"http://ns.adobe.com/xap/1.0/\0<x>SecretPlace</x>"),
            &segment(0xED, b"Photoshop 3.0\0SecretPlace"),
            &segment(0xFE, b"SecretPlace"),
            &plain[2..],
            b"SecretPlace trailer",
        ]
        .concat()
    }

    fn picture(doc: &Document) -> &Stream {
        doc.objects.values().find_map(|o| o.as_stream().ok().filter(|s| s.dict.get(b"Subtype").and_then(|t| t.as_name()).ok() == Some(b"Image"))).unwrap()
    }

    fn page(doc: &Document) -> (f32, f32) {
        let b = content::page_box(doc, *doc.get_pages().get(&1).unwrap());
        (b.width(), b.height())
    }

    fn has(hay: &[u8], needle: &str) -> bool {
        hay.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    #[test]
    fn jpegs_are_taken_over_without_private_details() {
        let file = photo(64, 48, 1);
        assert!(has(&file, "GPS 48") && has(&file, "SecretPlace"));
        let mut doc = to_pdf(&file, PictureLayout::default()).unwrap();
        let s = picture(&doc);
        assert_eq!(s.dict.get(b"Filter").unwrap().as_name().unwrap(), b"DCTDecode");
        // Not encoded again: the pixels are exactly the ones of the file.
        let (was, now) = (image::load_from_memory(&file).unwrap(), image::load_from_memory(&s.content).unwrap());
        assert!(was.to_rgb8() == now.to_rgb8());
        assert!(!has(&s.content, "Exif") && !has(&s.content, "GPS") && !has(&s.content, "SecretPlace"));
        assert!(compressor::decode_image(&doc, s).is_some(), "can be redacted and compressed");
        let mut pdf = Vec::new();
        doc.save_to(&mut pdf).unwrap();
        assert!(!has(&pdf, "GPS") && !has(&pdf, "SecretPlace"));
    }

    #[test]
    fn pages_suit_the_picture() {
        let layout = |page, margin_mm| PictureLayout { page, margin_mm };
        let wide = png(DynamicImage::ImageRgb8(corners(400, 200)));
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.6 && (a.1 - b.1).abs() < 0.6;
        assert!(near(page(&to_pdf(&wide, PictureLayout::default()).unwrap()), (841.9, 595.3)));
        assert!(near(page(&to_pdf(&wide, layout(PageSize::Letter, 0.0)).unwrap()), (792.0, 612.0)));
        assert!(near(page(&to_pdf(&wide, layout(PageSize::Fit, 10.0)).unwrap()), (841.9, 420.9)));
        // Stored sideways, shown upright: portrait.
        assert!(near(page(&to_pdf(&photo(64, 48, 6), PictureLayout::default()).unwrap()), (595.3, 841.9)));
        let (_, [x, y, w, h]) = place(400.0, 200.0, None, PictureLayout::default());
        assert!((x - 28.35).abs() < 0.1 && (w - 785.2).abs() < 0.2 && (h - w / 2.0).abs() < 0.1 && y > x);
        // A scan that knows its density keeps its size; a camera's made-up one is ignored.
        assert!(near(place(2480.0, 3508.0, Some(300.0), layout(PageSize::Fit, 0.0)).0, (595.2, 841.9)));
        assert!(near(place(4000.0, 3000.0, Some(72.0), layout(PageSize::Fit, 0.0)).0, (841.9, 631.4)));
    }

    #[test]
    fn transparency_becomes_white_and_depth_eight_bit() {
        let clear = RgbaImage::from_pixel(4, 4, Rgba([10, 20, 30, 0]));
        let doc = to_pdf(&png(DynamicImage::ImageRgba8(clear)), PictureLayout::default()).unwrap();
        let img = compressor::decode_image(&doc, picture(&doc)).unwrap();
        assert!(img.channels == 3 && img.pixels.iter().all(|&p| p == 255));
        let deep = DynamicImage::ImageLuma16(image::ImageBuffer::from_pixel(4, 4, image::Luma([0x8000u16])));
        let doc = to_pdf(&png(deep), PictureLayout::default()).unwrap();
        let img = compressor::decode_image(&doc, picture(&doc)).unwrap();
        assert!(img.channels == 1 && img.pixels.iter().all(|&p| p.abs_diff(128) <= 1));
    }

    #[test]
    fn written_pictures_know_their_resolution() {
        let img = DynamicImage::ImageRgb8(corners(40, 20));
        let png = write_png(&img, 300).unwrap();
        assert!(png_dpi(&png).is_some_and(|d| (d - 300.0).abs() < 0.1));
        assert!(image::load_from_memory(&png).unwrap().to_rgb8() == img.to_rgb8());
        assert_eq!(clean_jpeg(&write_jpeg(&img, 90, 150).unwrap()).unwrap().dpi, Some(150.0));
    }

    #[test]
    fn unreadable_files_are_refused() {
        assert!(!is_picture(b"%PDF-1.7"));
        assert!(to_pdf(&photo(64, 48, 1)[..40], PictureLayout::default()).is_err());
        assert!(to_pdf(b"\x89PNG\r\n\x1a\nnonsense", PictureLayout::default()).is_err());
    }

    /// Every EXIF orientation shows the same upright picture. Needs pdfium.
    #[test]
    fn all_orientations_are_shown_upright() {
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        for o in 1..=8u8 {
            let file = photo(80, 60, o);
            let mut upright = image::load_from_memory(&file).unwrap();
            upright.apply_orientation(Orientation::from_exif(o).unwrap());
            let mut doc = to_pdf(&file, PictureLayout { page: PageSize::Fit, margin_mm: 0.0 }).unwrap();
            let mut pdf = Vec::new();
            doc.save_to(&mut pdf).unwrap();
            let shown = crate::pdf::renderer::render_page(&pdf, None, 0, upright.width(), 0).unwrap().to_rgb8();
            assert!(shown.height().abs_diff(upright.height()) <= 1, "orientation {o}");
            for (x, y) in [(8, 8), (upright.width() - 9, 8), (8, upright.height() - 9), (upright.width() - 9, upright.height() - 9)] {
                let (a, b) = (upright.to_rgb8().get_pixel(x, y).0, shown.get_pixel(x, y.min(shown.height() - 1)).0);
                assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 25), "orientation {o} at {x},{y}: {a:?} {b:?}");
            }
        }
    }
}
