//! API HTTP cục bộ, máy khách, lệnh `bf` và MCP. Dịch từ packages/api/src.
pub mod jsnum;
pub mod token;
pub mod variant;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "server")]
pub mod core_impl;
#[cfg(feature = "server")]
pub mod serve;
pub mod client;
pub mod cli;
pub mod mcp;
#[cfg(feature = "server")]
pub mod ipc;
