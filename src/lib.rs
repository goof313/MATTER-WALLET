//! The wallet as a library, so its service can be tested the way a browser
//! reaches it. The binary is a thin shell around this.

pub mod serve;
pub mod store;

pub use serve::router;
