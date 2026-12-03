//! Tree-sitter parsing and file walking for the code map.

mod common;
mod csharp;
mod parser;
mod python;
mod rust;
mod script;
mod source;

pub use parser::TreeSitterParser;
pub use source::FsCodeSource;
