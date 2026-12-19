//! Native presentation and host input. Hardware and persistence ownership stay
//! in the independent session crate, outside the UI and audio callback.
#![forbid(unsafe_code)]
pub mod backend;
pub mod preferences;
pub mod startup;
pub mod ui;
mod updates;
