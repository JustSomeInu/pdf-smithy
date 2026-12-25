//! Page numbers printed onto the output pages.

use lopdf::{Document, Object, ObjectId};
use serde::Deserialize;

use super::content;
use super::geom::display_to_user;
use super::ocr::ocr_font;
use super::std_widths;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NumberPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    #[default]
    BottomCenter,
    BottomRight,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageNumbers {
    #[serde(default)]
    pub position: NumberPosition,
    /// Number of the first numbered page.
    pub start: u32,
    /// Print `3 / 12` instead of `3`.
    #[serde(default)]
    pub show_total: bool,
    /// Leave the first page (a cover) blank and start on the second.
    #[serde(default)]
    pub skip_first: bool,
}

const FONT_SIZE: f32 = 10.0;
/// Distance from the page edges (half an inch).
const MARGIN: f32 = 36.0;

impl PageNumbers {
    /// What to print on output page `index` (zero-based) of `count`.
    pub fn label(&self, index: usize, count: usize) -> Option<String> {
        let skipped = self.skip_first as usize;
        let n = index.checked_sub(skipped)? as u64 + self.start as u64;
        let last = (count - skipped) as u64 + self.start as u64 - 1;
        Some(if self.show_total { format!("{n} / {last}") } else { n.to_string() })
    }
}

/// Prints the numbers upright as displayed, inside each page's visible (cropped) box.
pub fn paint(doc: &mut Document, pages: &[ObjectId], opts: &PageNumbers) -> Result<(), String> {
    use NumberPosition::*;
    let font = ocr_font(doc);
    for (i, &page_id) in pages.iter().enumerate() {
        let Some(label) = opts.label(i, pages.len()) else { continue };
        let bbox = content::page_box(doc, page_id);
        let rotation = content::page_rotation(doc, page_id);
        let (w, h) = if rotation % 180 == 0 { (bbox.width(), bbox.height()) } else { (bbox.height(), bbox.width()) };
        let text_w = label.bytes().filter_map(|b| std_widths::width("Helvetica", b as u32)).sum::<f32>() / 1000.0 * FONT_SIZE;
        // Keep small pages usable: never let the margin eat more than a tenth of the page.
        let (mx, my) = (MARGIN.min(w * 0.1), MARGIN.min(h * 0.1));
        let x = match opts.position {
            TopLeft | BottomLeft => mx,
            TopCenter | BottomCenter => (w - text_w) / 2.0,
            TopRight | BottomRight => w - mx - text_w,
        };
        let baseline = match opts.position {
            TopLeft | TopCenter | TopRight => my + FONT_SIZE * 0.7,
            _ => h - my,
        };
        let at = |x: f32, y: f32| display_to_user(&bbox, rotation, x / w, y / h);
        let (o, right, up) = (at(x, baseline), at(x + 1.0, baseline), at(x, baseline - 1.0));
        let ops = format!(
            "q BT /AnvNum {FONT_SIZE} Tf 0 g {:.4} {:.4} {:.4} {:.4} {:.3} {:.3} Tm ({label}) Tj ET Q\n",
            right.0 - o.0,
            right.1 - o.1,
            up.0 - o.0,
            up.1 - o.1,
            o.0,
            o.1
        );
        let mut resources = content::page_resources(doc, page_id);
        content::add_font(doc, &mut resources, b"AnvNum", font);
        doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?.set("Resources", Object::Dictionary(resources));
        content::wrap_and_append(doc, page_id, ops.into_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::testutil::{page_texts, text_pdf};

    fn opts(position: NumberPosition) -> PageNumbers {
        PageNumbers { position, start: 1, show_total: false, skip_first: false }
    }

    #[test]
    fn labels_follow_start_total_and_cover() {
        let mut o = PageNumbers { start: 5, show_total: true, ..opts(NumberPosition::BottomCenter) };
        assert_eq!(o.label(0, 3).as_deref(), Some("5 / 7"));
        o.skip_first = true;
        assert_eq!(o.label(0, 3), None);
        assert_eq!(o.label(1, 3).as_deref(), Some("5 / 6"));
        o.show_total = false;
        assert_eq!(o.label(2, 3).as_deref(), Some("6"));
        assert_eq!(o.label(0, 1), None);
    }

    #[test]
    fn prints_on_every_page_and_keeps_its_text() {
        let mut doc = text_pdf(&["one", "two"]);
        let ids: Vec<_> = doc.get_pages().values().copied().collect();
        paint(&mut doc, &ids, &opts(NumberPosition::BottomCenter)).unwrap();
        assert_eq!(page_texts(&doc), ["one1", "two2"]);
    }

    /// Reads the position back through pdfium, on a rotated and cropped page.
    #[test]
    fn sits_in_the_displayed_corner() {
        if !crate::pdf::renderer::init(None) {
            eprintln!("pdfium not available; skipping");
            return;
        }
        for rotate in [0, 90, 180, 270] {
            let mut doc = text_pdf(&[""]);
            let id = *doc.get_pages().get(&1).unwrap();
            let d = doc.get_dictionary_mut(id).unwrap();
            d.set("Rotate", rotate);
            d.set("CropBox", vec![100.into(), 100.into(), 500.into(), 700.into()]);
            paint(&mut doc, &[id], &PageNumbers { start: 42, ..opts(NumberPosition::BottomRight) }).unwrap();
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes).unwrap();
            let img = crate::pdf::renderer::render_page(&bytes, None, 0, 400, 0).unwrap().to_luma8();
            let (w, h) = img.dimensions();
            let dark: Vec<_> = img.enumerate_pixels().filter(|(_, _, p)| p[0] < 128).map(|(x, y, _)| (x, y)).collect();
            assert!(!dark.is_empty(), "rotate {rotate}");
            assert!(dark.iter().all(|&(x, y)| x > w * 8 / 10 && y > h * 85 / 100 && x < w && y < h), "rotate {rotate}: {dark:?}");
            let xs = dark.iter().map(|p| p.0);
            let ys = dark.iter().map(|p| p.1);
            assert!(xs.clone().max().unwrap() - xs.min().unwrap() > ys.clone().max().unwrap() - ys.min().unwrap(), "upright at {rotate}");
        }
    }
}
