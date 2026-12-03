//! Tree-sitter parsing and file walking for the code map.

mod common;
mod parser;
mod rust;
mod script;
mod source;

pub use parser::TreeSitterParser;
pub use source::FsCodeSource;
