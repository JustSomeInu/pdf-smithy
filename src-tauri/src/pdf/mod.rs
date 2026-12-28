//! Native PDF pipeline: rendering (pdfium), structure (lopdf), images, redaction, OCR.
//!
//! Nothing here shells out to an external tool; every transformation runs in-process.

pub mod assembler;
pub mod compare;
pub mod compressor;
pub mod content;
pub mod covered;
pub mod forms;
pub mod geom;
pub mod markup;
pub mod metadata;
pub mod numbering;
pub mod ocr;
pub mod outline;
pub mod overlay;
pub mod picture;
pub mod redactor;
pub mod register;
pub mod renderer;
pub mod search;
pub mod side_by_side;
pub mod stamp;
pub mod std_widths;
pub mod textfont;

#[cfg(test)]
pub mod testutil;
