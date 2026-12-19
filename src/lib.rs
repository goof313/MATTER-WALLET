//! The wallet as a library, so its service can be tested the way a browser
//! reaches it. The binary is a thin shell around this.

pub mod app;
pub mod serve;
pub mod store;
pub mod vault;

pub use serve::router;
