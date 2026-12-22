mod node;

#[cfg(feature = "browser")]
mod browser;

#[cfg(feature = "async")]
pub use node::json_file_preset;
#[cfg(feature = "async")]
pub use node::json_file_preset_auto;
pub use node::json_file_sync_preset;
pub use node::json_file_sync_preset_auto;

#[cfg(feature = "browser")]
pub use browser::{local_storage_preset, session_storage_preset};
