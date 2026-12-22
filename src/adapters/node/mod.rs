mod data_file;
pub(crate) mod json_file;
mod text_file;

#[cfg(feature = "async")]
pub use data_file::DataFile;
pub use data_file::DataFileSync;
#[cfg(feature = "async")]
pub use json_file::JSONFile;
pub use json_file::JSONFileSync;
#[cfg(feature = "async")]
pub use text_file::TextFile;
pub use text_file::TextFileSync;
