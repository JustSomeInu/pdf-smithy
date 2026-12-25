//! Document metadata: the trailer `/Info` dictionary and XMP `/Metadata` streams.

use lopdf::{decode_text_string, text_string, Dictionary, Document, Object};
use serde::{Deserialize, Serialize};

use super::content::resolve;

const INFO_KEYS: [(&str, &[u8]); 8] = [
    ("title", b"Title"),
    ("author", b"Author"),
    ("subject", b"Subject"),
    ("keywords", b"Keywords"),
    ("creator", b"Creator"),
    ("producer", b"Producer"),
    ("creationDate", b"CreationDate"),
    ("modDate", b"ModDate"),
];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataFields {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub mod_date: Option<String>,
}

impl MetadataFields {
    fn slot(&mut self, key: &str) -> &mut Option<String> {
        match key {
            "title" => &mut self.title,
            "author" => &mut self.author,
            "subject" => &mut self.subject,
            "keywords" => &mut self.keywords,
            "creator" => &mut self.creator,
            "producer" => &mut self.producer,
            "creationDate" => &mut self.creation_date,
            _ => &mut self.mod_date,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == MetadataFields::default()
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataReport {
    pub fields: MetadataFields,
    pub has_info: bool,
    pub has_xmp: bool,
    /// Number of non-empty `/Info` entries plus XMP packets: what "Strip Metadata" removes.
    pub found_count: usize,
    pub was_encrypted: bool,
    pub has_forms: bool,
}

fn info_dict(doc: &Document) -> Option<&Dictionary> {
    let obj = doc.trailer.get(b"Info").ok()?;
    resolve(doc, obj).as_dict().ok()
}

/// PDF date `D:20240131120000+01'00'` -> `2024-01-31 12:00:00`; other strings unchanged.
fn pretty_date(s: &str) -> String {
    let d = s.trim_start_matches("D:");
    if d.len() >= 14 && d[..14].bytes().all(|b| b.is_ascii_digit()) {
        format!("{}-{}-{} {}:{}:{}", &d[0..4], &d[4..6], &d[6..8], &d[8..10], &d[10..12], &d[12..14])
    } else {
        s.to_string()
    }
}

fn xmp_stream_count(doc: &Document) -> usize {
    doc.objects
        .values()
        .filter(|o| match o {
            Object::Stream(s) => s.dict.get(b"Type").and_then(|t| t.as_name()).map(|n| n == b"Metadata").unwrap_or(false),
            _ => false,
        })
        .count()
}

pub fn inspect(doc: &Document) -> MetadataReport {
    let mut fields = MetadataFields::default();
    let mut count = 0;
    if let Some(info) = info_dict(doc) {
        for (name, key) in INFO_KEYS {
            if let Ok(v) = info.get(key) {
                if let Ok(s) = decode_text_string(resolve(doc, v)) {
                    let s = s.trim().to_string();
                    if !s.is_empty() {
                        count += 1;
                        *fields.slot(name) = Some(if name.ends_with("Date") { pretty_date(&s) } else { s });
                    }
                }
            }
        }
    }
    let xmp = xmp_stream_count(doc);
    let has_forms = doc.catalog().map(|c| c.has(b"AcroForm")).unwrap_or(false);
    MetadataReport {
        fields,
        has_info: info_dict(doc).is_some(),
        has_xmp: xmp > 0,
        found_count: count + xmp,
        was_encrypted: doc.was_encrypted(),
        has_forms,
    }
}

/// Everything the metadata says, by where it says it.
pub fn texts(doc: &Document) -> Vec<(&'static str, String)> {
    let info = info_dict(doc).into_iter().flat_map(|d| d.iter()).filter_map(|(key, v)| {
        let name = INFO_KEYS.iter().find(|k| k.1 == key.as_slice()).map_or("other", |k| k.0);
        Some((name, decode_text_string(resolve(doc, v)).ok()?))
    });
    let xmp = doc.objects.values().filter_map(|o| {
        let s = o.as_stream().ok().filter(|s| s.dict.get(b"Type").and_then(|t| t.as_name()).is_ok_and(|n| n == b"Metadata"))?;
        let bytes = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
        // Values stand between the tags.
        let text = String::from_utf8_lossy(&bytes);
        Some(("XMP", text.split('<').filter_map(|t| t.split_once('>')).map(|t| t.1).collect::<Vec<_>>().join(" ")))
    });
    info.chain(xmp).collect()
}

/// Removes `/Info`, every XMP `/Metadata` stream reference and `/PieceInfo` private data.
/// The orphaned objects disappear on the next `prune_objects`.
pub fn strip(doc: &mut Document) -> usize {
    let mut removed = 0;
    if doc.trailer.remove(b"Info").is_some() {
        removed += 1;
    }
    for obj in doc.objects.values_mut() {
        let dict = match obj {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &mut s.dict,
            _ => continue,
        };
        // Leave the XMP stream objects themselves alone; just unlink them.
        if dict.get(b"Type").and_then(|t| t.as_name()).map(|n| n == b"Metadata").unwrap_or(false) {
            continue;
        }
        for key in [&b"Metadata"[..], b"PieceInfo"] {
            if dict.remove(key).is_some() {
                removed += 1;
            }
        }
    }
    doc.prune_objects();
    removed
}

/// Writes `fields` into `/Info`: `Some("")` deletes a key, `None` leaves it as is.
pub fn apply(doc: &mut Document, fields: &MetadataFields) {
    let mut info = info_dict(doc).cloned().unwrap_or_default();
    let mut f = fields.clone();
    for (name, key) in INFO_KEYS {
        if let Some(v) = f.slot(name).take() {
            if v.trim().is_empty() {
                info.remove(key);
            } else {
                info.set(key.to_vec(), text_string(v.trim()));
            }
        }
    }
    if info.is_empty() {
        doc.trailer.remove(b"Info");
    } else {
        let id = doc.add_object(info);
        doc.trailer.set("Info", Object::Reference(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::testutil::{text_pdf, with_metadata};

    #[test]
    fn inspects_info_and_xmp() {
        let mut doc = text_pdf(&["x"]);
        with_metadata(&mut doc);
        let r = inspect(&doc);
        assert_eq!(r.fields.author.as_deref(), Some("Jane Secret"));
        assert_eq!(r.fields.creation_date.as_deref(), Some("2024-01-31 12:00:00"));
        assert!(r.has_xmp);
        assert_eq!(r.found_count, 4);
    }

    #[test]
    fn strips_info_and_xmp_from_saved_output() {
        let mut doc = text_pdf(&["x"]);
        with_metadata(&mut doc);
        assert!(strip(&mut doc) >= 2);
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        let hay = String::from_utf8_lossy(&buf);
        assert!(!hay.contains("Jane Secret"), "author survived");
        assert!(!hay.contains("x:xmpmeta"), "XMP packet survived");
        let reloaded = Document::load_mem(&buf).unwrap();
        let r = inspect(&reloaded);
        assert_eq!(r.found_count, 0);
        assert!(!r.has_xmp);
    }

    #[test]
    fn apply_sets_and_clears_fields() {
        let mut doc = text_pdf(&["x"]);
        with_metadata(&mut doc);
        apply(&mut doc, &MetadataFields { title: Some("New".into()), author: Some(String::new()), ..Default::default() });
        let r = inspect(&doc);
        assert_eq!(r.fields.title.as_deref(), Some("New"));
        assert_eq!(r.fields.author, None);
        assert_eq!(r.fields.producer.as_deref(), Some("SecretWriter 9"));
    }
}
