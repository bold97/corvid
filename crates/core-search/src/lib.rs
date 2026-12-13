//! Full-text search for Corvid.
//!
//! The MVP uses SQLite FTS5 with a Chinese-aware tokenizer (jieba or trigram); a larger index can
//! move to Tantivy later. The index is local, rebuildable, and never leaves the machine.
//!
//! The scaffold has no implementation yet; see `ROADMAP.md` M5.
