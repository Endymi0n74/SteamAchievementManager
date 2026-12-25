//! Pure logic and Windows bindings shared by the Rust SAM binaries.
//!
//! Layering (same rule as the C# project): the UI crates only talk to this
//! crate; raw Steam interfaces and Win32 calls stay inside this crate.

pub mod errors;
pub mod games;
pub mod http;
pub mod keyvalue;
pub mod schema;
pub mod stats;
pub mod steam;
pub mod time;
pub mod update;
pub mod win;
