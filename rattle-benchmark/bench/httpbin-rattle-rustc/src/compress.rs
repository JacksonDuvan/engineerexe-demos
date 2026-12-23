//! Encoders for the four content codings that httpbin serves. They share one match finder and one
//! builder of Huffman codes.

mod bits;
mod brotli;
mod deflate;
mod huffman;
mod matches;
mod zstd;

pub use brotli::brotli;
pub use deflate::{gzip, zlib};
pub use zstd::zstd;
