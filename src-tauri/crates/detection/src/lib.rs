//! Real-time Bible verse detection for the Rhema application.
//!
//! Combines direct pattern matching and semantic vector search into a
//! unified pipeline that identifies Bible references in sermon transcripts.
//!
//! # Key types
//!
//! - [`DetectionPipeline`] — orchestrates all detection strategies
//! - [`DirectDetector`] — regex and Aho-Corasick pattern matching
//! - [`SemanticDetector`] — ONNX embedding and vector similarity search
//! - [`Detection`], [`VerseRef`] — detection results
//!
//! # Feature flags
//!
//! - `onnx` — enables ONNX Runtime for local embedding inference
//! - `vector-search` — enables HNSW vector index for similarity search

pub mod types;
pub mod error;
pub mod direct;
pub mod fusion;
pub mod semantic;
pub mod merger;
pub mod pipeline;
pub mod sentence_buffer;
pub mod reading_mode;
pub mod partial_confirm;
pub mod malayalam_quotes;
mod passage;
mod read_along;
pub mod early;

pub use types::*;
pub use error::*;
pub use direct::detector::{BooklessRequest, DirectDetector};
pub use chorus_refparse::malayalam::VerseIndex as MalayalamVerseIndex;
pub use semantic::detector::SemanticDetector;
pub use merger::{DetectionMerger, MergedDetection};
pub use pipeline::DetectionPipeline;
pub use sentence_buffer::SentenceBuffer;
pub use reading_mode::{ReadingMode, ReadingAdvance, ChapterChange};
pub use partial_confirm::PartialConfirmer;
pub use malayalam_quotes::MalayalamQuotes;
pub use passage::Passage;
pub use read_along::ReadAlong;
pub use early::EarlyListener;

#[cfg(feature = "onnx")]
pub use semantic::onnx_embedder::OnnxEmbedder;

#[cfg(feature = "vector-search")]
pub use semantic::hnsw_index::HnswVectorIndex;
