//! LawyerX core. Nothing in this crate touches an operating-system API, so all of it
//! is unit-testable on any platform.
// Byte-wise pixel loops read better as chunks_exact(4) than as_chunks; and a few worker
// entry points genuinely take many independent values.
#![allow(clippy::chunks_exact_to_as_chunks, clippy::too_many_arguments)]

pub mod ai;
pub mod annotate;
pub mod background;
pub mod beautify;
pub mod bgremove;
pub mod emoji;
pub mod bitmap;
pub mod fastpng;
pub mod qr;
pub mod stitch;
pub mod textlinks;
pub mod yuv;
pub mod effects;
pub mod net;
pub mod encode;
pub mod geom;
pub mod gifanim;
pub mod gifenc;
pub mod hash;
pub mod indexer;
pub mod metadata;
pub mod mousehl;
pub mod history;
pub mod netmon;
pub mod ocr;
pub mod redact;
pub mod ruler;
pub mod imagetools;
pub mod scrollstitch;
pub mod sharex;
pub mod update;
pub mod upload;
pub mod winstyle;

pub use bitmap::Bitmap;
pub use geom::{Point, Rect};
