//! The build check: see `tests/build_check.rs`. This crate has no code of its own; its test reads
//! the workspace's dependency graph and source files and fails when the architecture is broken
//! (docs/architecture/renderer-interface.md, section 1b, and docs/architecture/restructure-plan.md,
//! phase 0).
