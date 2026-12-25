/// aPHP runtime library.
///
/// This module defines the runtime support that gets linked into compiled binaries.
/// Includes reference counting, string operations, array operations, etc.
#[allow(dead_code)]
pub struct Runtime;

#[allow(dead_code)]
impl Runtime {
    pub fn version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }
}
