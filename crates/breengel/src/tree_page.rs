//! The live page that a compositor publishes the tree of its own windows in.
pub type Page<'a> = breengel_system::tree_page::Page<'a, crate::tree::Tree>;
