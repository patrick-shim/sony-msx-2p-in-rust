//! MSX 3D Studio V9988 host tools: capture templates, asset packs, a CPU
//! reference compositor with 2.5D lighting, and draft upscaling. The emulator
//! core only supplies per-line tile/sprite identities; this crate owns files.
pub mod collect;
pub mod compose;
pub mod headless;
pub mod image;
pub mod pack;
pub mod upscale;

pub use sony_msx::devices::vdp::capture::{EnhancedFrame, LineCapture, SpriteRef, TileRef};
