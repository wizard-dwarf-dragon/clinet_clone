//! `cargo run -p benilla-formats --example where` — print the resolved vanilla `Data` directory,
//! or nothing at all when there is no install.
//!
//! `scripts/gates.sh`'s `resolve_wow` is the only caller. It exports the answer as `$WOW_DATA` for
//! the run, so the data-gated half of the suite can find the install the same way the client does
//! — and it folds the answer into the memo key, so a gates verdict stamped WITHOUT an install is
//! never reused once there is one.
//!
//! Restored after it went missing: `cargo run --example where` on an absent example prints its
//! error to stderr, which `resolve_wow` sends to `/dev/null`, and returns empty through `|| true`.
//! That reads exactly like "no install", so roughly 1,600 data-gated tests and the enforcer gate
//! skipped in silence and the run still said ALL GATES GREEN.
fn main() {
    if let Some(data) = benilla_formats::wow_data() {
        println!("{}", data.display());
    }
}
