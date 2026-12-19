//! Owned hardware devices. Devices expose registers and byte transfers rather
//! than retaining references to the CPU or to one another.
pub mod cartridge;
pub mod chipset;
pub mod fdc;
pub mod firmware;
pub mod memory;
pub mod ppi;
pub mod psg;
pub mod rtc;
pub mod scc;
pub mod sram;
pub mod vdp;
pub mod ym2413;
