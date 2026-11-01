//! Every `DBFilesClient/*.dbc` the player's chain holds, with its header shape.
//!
//! A DBC header is `WDBC`, then record count, field count, record size and string-block size
//! (`0x4c7c20` reads it). The **field count is the layout**: a decoder keyed to a column index
//! reads the wrong column the moment it moves, and that is a defect. The record count is just how
//! much data the realm ships, and a golden that pins one is a canary, not a contract.
//!
//! `cargo run -q -p benilla-formats --example dbc_shapes`
fn main() -> anyhow::Result<()> {
    let data = benilla_formats::wow_data()
        .ok_or_else(|| anyhow::anyhow!("no client data (set WOW_DATA)"))?;
    let mut chain = benilla_formats::open_chain(&data)?;
    let mut names: Vec<String> = chain
        .list_under("DBFilesClient")?
        .into_iter()
        .map(|e| e.name)
        .filter(|f| f.to_ascii_lowercase().ends_with(".dbc"))
        .collect();
    names.sort();
    names.dedup();
    println!(
        "{:<44} {:>8} {:>7} {:>8} {:>9}",
        "dbc", "records", "fields", "recsize", "strings"
    );
    for name in names {
        let Ok(bytes) = chain.read_file(&name) else {
            continue;
        };
        if bytes.len() < 20 || &bytes[..4] != b"WDBC" {
            continue;
        }
        let u = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let leaf = name.rsplit(['\\', '/']).next().unwrap_or(&name);
        println!(
            "{:<44} {:>8} {:>7} {:>8} {:>9}",
            leaf,
            u(4),
            u(8),
            u(12),
            u(16)
        );
    }
    Ok(())
}
