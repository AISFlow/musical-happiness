//! The global allocator the harness runs with: the system's, as the server's.
//!
//! To measure another, add its crate and declare it here as a server would declare it
//! (`#[global_allocator] static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;`), name
//! it in [`NAME`], and run every scenario in rounds that interleave it with `system`.

/// The allocator's name in the results.
pub const NAME: &str = "system";
