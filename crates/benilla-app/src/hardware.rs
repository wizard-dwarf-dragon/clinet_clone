//! **The first boot's hardware grade**: which Graphics Preset rung this machine is recommended.
//!
//! The reference does the same job with `hwDetect`: `DetectHardware` (`0x641260`) matches the
//! adapter against a `VideoHardware.dbc` row and rewrites sixteen video CVars from it before the
//! first frame (`cvars.rs`, the `gxMultisample` and `trilinear` rows). That table stops in 2006
//! and every GPU made since lands on its fallback row, so ours is a grammar over the adapter's
//! NAME instead — the model number a vendor prints is the one description of a GPU that every
//! backend and driver reports the same way. wgpu exposes no VRAM figure and no benchmark, and a
//! boot-time benchmark would cost every launch a stall to answer a question asked once.
//!
//! **What the top rung means.** [`Tier::Ultra`] is not "every dial at its maximum": it is the
//! owner's own running configuration on a Radeon RX 7900 XTX at 1440p, which is what
//! `cvars::GRAPHICS_PRESETS`' Ultra column and `cvars::MACHINE_ROWS` spell between them
//! (`the_top_grade_is_the_owners_configuration`). The grade asks "is this GPU in that class", and
//! each rung below is that configuration with its costly lanes stepped down.
//!
//! **It is a guess, and it says so.** The grade is applied once, to a `config.toml` that carries
//! no graphics row at all (`Cvars::seed_hardware`); after that the rows are the player's. The
//! Graphics Preset dropdown's "Recommended" entry re-applies it on request, and the boot log names
//! the adapter and the rung it was given.

use wgpu::DeviceType;

/// A Graphics Preset rung, as a grade. Ordered: a later one costs more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tier {
    Classic,
    Low,
    Medium,
    High,
    Ultra,
}

impl Tier {
    /// The rung's name in `cvars::GRAPHICS_PRESET_NAMES`.
    pub(crate) const fn rung(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Ultra => "Ultra",
        }
    }

    /// One rung cheaper, never below Low: a mobile part is graded against its desktop namesake,
    /// and Classic is reserved for a machine with no GPU at all.
    const fn down(self) -> Self {
        match self {
            Self::Ultra => Self::High,
            Self::High => Self::Medium,
            Self::Medium | Self::Low => Self::Low,
            Self::Classic => Self::Classic,
        }
    }
}

/// A machine with this many hardware threads or fewer is capped at Medium whatever its GPU: this
/// client is main-thread bound (`docs/GRAPHICS.md`, "The budget"), and the rungs above Medium
/// spend main thread — view distance, shadow casters, ground clutter — not just GPU.
const FEW_THREADS: usize = 4;

/// Software rasterisers. Named, because they report `DeviceType::Cpu` on Vulkan but `Other` on GL.
const SOFTWARE: [&str; 5] = [
    "llvmpipe",
    "lavapipe",
    "softpipe",
    "swiftshader",
    "microsoft basic render",
];

/// Integrated parts in a discrete Medium card's class, by the model string they report. The Steam
/// Deck's is here by its driver codename: it reports as "AMD Custom GPU 0405", and it drives an
/// 800p panel.
const STRONG_INTEGRATED: [&str; 6] = ["880m", "890m", "8050s", "8060s", "vangogh", "arc graphics"];

/// The rung for an adapter: its name's grade, else its device type's, stepped down for a mobile
/// part and capped for a small CPU. `threads` is `std::thread::available_parallelism`.
pub(crate) fn grade(name: &str, device_type: DeviceType, threads: usize) -> Tier {
    let n = normalise(name);
    let mut tier = by_name(&n).unwrap_or(match device_type {
        // An unlisted discrete card keeps the rung every install had before there was a grade.
        DeviceType::DiscreteGpu => Tier::High,
        DeviceType::IntegratedGpu | DeviceType::VirtualGpu => Tier::Low,
        DeviceType::Cpu => Tier::Classic,
        // What a GL backend reports for everything.
        DeviceType::Other => Tier::Medium,
    });
    if mobile(&n) {
        tier = tier.down();
    }
    if threads <= FEW_THREADS {
        tier = tier.min(Tier::Medium);
    }
    tier
}

/// Lowercased and single-spaced, with the trademark furniture Windows drivers print removed, so
/// "Intel(R) Arc(TM) A770" and Mesa's "Intel Arc A770" read alike.
fn normalise(name: &str) -> String {
    let bare = name
        .to_ascii_lowercase()
        .replace("(r)", " ")
        .replace("(tm)", " ")
        .replace(['®', '™'], " ");
    // One space between words, so a two-word model ("arc graphics") matches across the gap the
    // furniture left.
    bare.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The digits a model token opens with, past one leading letter ("a770", "b580"), and whatever
/// follows them ("m" on "6800m").
fn model(token: &str) -> Option<(u32, &str)> {
    let digits_at = usize::from(
        token.len() > 1
            && token.as_bytes()[0].is_ascii_alphabetic()
            && token.as_bytes()[1].is_ascii_digit(),
    );
    let rest = &token[digits_at..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let number = rest[..end].parse().ok()?;
    Some((number, &rest[end..]))
}

/// The model token after a family word ("rtx", "rx", …), if the name carries one.
fn model_after<'a>(n: &'a str, family: &str) -> Option<(u32, &'a str)> {
    let mut tokens = n.split_whitespace();
    tokens.find(|t| *t == family)?;
    model(tokens.next()?)
}

/// Whether the model is a laptop part: said outright, or the `M` (and, on Radeon, `S`) a mobile
/// model number ends in.
fn mobile(n: &str) -> bool {
    if ["laptop", "max-q", "mobile"].iter().any(|w| n.contains(w)) {
        return true;
    }
    ["rtx", "gtx", "rx", "arc"].iter().any(|family| {
        model_after(n, family)
            .is_some_and(|(_, suffix)| suffix == "m" || (*family == "rx" && suffix == "s"))
    })
}

/// The grade a name spells, or `None` when it names no model this grammar knows.
fn by_name(n: &str) -> Option<Tier> {
    if SOFTWARE.iter().any(|s| n.contains(s)) {
        return Some(Tier::Classic);
    }
    if let Some((m, _)) = model_after(n, "rtx") {
        return Some(rtx(m));
    }
    if let Some((m, _)) = model_after(n, "gtx") {
        return Some(gtx(m));
    }
    if let Some((m, _)) = model_after(n, "rx") {
        return Some(radeon_rx(m));
    }
    if let Some((m, _)) = model_after(n, "arc") {
        // A770/A750/A580/B580/B570 against A380/A310.
        return Some(if m >= 500 { Tier::High } else { Tier::Medium });
    }
    if n.contains("rx vega") || n.contains("radeon vii") {
        return Some(Tier::High);
    }
    if n.contains("apple m") {
        let big = ["pro", "max", "ultra"].iter().any(|w| n.contains(w));
        return Some(if big { Tier::High } else { Tier::Medium });
    }
    if STRONG_INTEGRATED.iter().any(|s| n.contains(s)) {
        return Some(Tier::Medium);
    }
    // "uhd graphics" contains "hd graphics", so the newer family is asked first.
    if n.contains("iris") || n.contains("uhd graphics") || n.contains("xe graphics") {
        return Some(Tier::Low);
    }
    if n.contains("hd graphics") {
        return Some(Tier::Classic);
    }
    None
}

/// GeForce RTX: the thousands are the generation, the last two digits the class.
fn rtx(m: u32) -> Tier {
    match (m / 1000, m % 100) {
        // The workstation line ("RTX A4000") has no class digits.
        (_, class) if class < 50 => Tier::High,
        (2, _) => Tier::High,
        (3, 50) => Tier::Medium,
        (3, 60 | 70) => Tier::High,
        (_, 50 | 60) => Tier::High,
        _ => Tier::Ultra,
    }
}

/// GeForce GTX: 10- and 16-series by class, and the 900/700 flagships that still run Medium.
fn gtx(m: u32) -> Tier {
    match (m / 100, m % 100) {
        (10, class) if class >= 70 => Tier::High,
        (10, 60) | (16, 50..) => Tier::Medium,
        (9, 70..) | (7, 80..) => Tier::Medium,
        _ => Tier::Low,
    }
}

/// Radeon RX: four digits are generation and class (7900, 6700); the 9000s moved the class to the
/// tens (9070); three digits are Polaris (480, 580).
fn radeon_rx(m: u32) -> Tier {
    match m {
        9000.. if m % 1000 >= 70 => Tier::Ultra,
        9000.. => Tier::High,
        5000..=5999 => match (m % 1000) / 100 {
            6.. => Tier::High,
            5 => Tier::Medium,
            _ => Tier::Low,
        },
        6000..=8999 => match (m % 1000) / 100 {
            8.. => Tier::Ultra,
            6 | 7 => Tier::High,
            4 | 5 => Tier::Medium,
            _ => Tier::Low,
        },
        0..=999 if m % 100 >= 70 => Tier::Medium,
        _ => Tier::Low,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANY: usize = 16;

    /// Real adapter strings, as Vulkan on Linux and DX12/Vulkan on Windows report them.
    #[test]
    fn real_adapter_names_grade_where_their_class_sits() {
        use DeviceType::{DiscreteGpu as D, IntegratedGpu as I};
        for (name, kind, want) in [
            // The owner's machine: the definition of the top rung.
            ("AMD Radeon RX 7900 XTX (RADV NAVI31)", D, Tier::Ultra),
            ("NVIDIA GeForce RTX 4090", D, Tier::Ultra),
            ("NVIDIA GeForce RTX 5070 Ti", D, Tier::Ultra),
            ("NVIDIA GeForce RTX 3080", D, Tier::Ultra),
            ("AMD Radeon RX 6800 XT", D, Tier::Ultra),
            ("AMD Radeon RX 9070 XT", D, Tier::Ultra),
            ("NVIDIA GeForce RTX 3070", D, Tier::High),
            ("NVIDIA GeForce RTX 4060", D, Tier::High),
            ("NVIDIA GeForce RTX 2060 SUPER", D, Tier::High),
            ("NVIDIA GeForce GTX 1080 Ti", D, Tier::High),
            ("NVIDIA RTX A4000", D, Tier::High),
            ("AMD Radeon RX 6700 XT", D, Tier::High),
            ("AMD Radeon RX 5700 XT (RADV NAVI10)", D, Tier::High),
            ("AMD Radeon RX 9060 XT", D, Tier::High),
            ("Radeon RX Vega", D, Tier::High),
            ("Intel(R) Arc(TM) A770 Graphics", D, Tier::High),
            ("Intel(R) Arc(tm) B580 Graphics (BMG G21)", D, Tier::High),
            ("NVIDIA GeForce RTX 3050", D, Tier::Medium),
            ("NVIDIA GeForce GTX 1660 SUPER", D, Tier::Medium),
            ("NVIDIA GeForce GTX 1060 6GB", D, Tier::Medium),
            ("NVIDIA GeForce GTX 970", D, Tier::Medium),
            ("Radeon RX 580 Series", D, Tier::Medium),
            ("AMD Radeon RX 6500 XT", D, Tier::Medium),
            ("Intel(R) Arc(TM) A380 Graphics", D, Tier::Medium),
            ("AMD Custom GPU 0405 (RADV VANGOGH)", I, Tier::Medium),
            ("AMD Radeon 890M Graphics", I, Tier::Medium),
            ("Intel(R) Arc(TM) Graphics", I, Tier::Medium),
            ("Apple M1", I, Tier::Medium),
            ("Apple M3 Max", I, Tier::High),
            ("NVIDIA GeForce GTX 1050 Ti", D, Tier::Low),
            ("NVIDIA GeForce GTX 750 Ti", D, Tier::Low),
            ("Radeon RX 560 Series", D, Tier::Low),
            ("Intel(R) Iris(R) Xe Graphics", I, Tier::Low),
            ("Intel(R) UHD Graphics 630 (CFL GT2)", I, Tier::Low),
            ("AMD Radeon(TM) Graphics", I, Tier::Low),
            ("AMD Radeon Vega 8 Graphics", I, Tier::Low),
            ("Intel(R) HD Graphics 4000", I, Tier::Classic),
            (
                "llvmpipe (LLVM 17.0.6, 256 bits)",
                DeviceType::Cpu,
                Tier::Classic,
            ),
        ] {
            assert_eq!(grade(name, kind, MANY), want, "{name}");
        }
    }

    #[test]
    fn a_mobile_part_grades_one_rung_under_its_namesake() {
        let d = DeviceType::DiscreteGpu;
        assert_eq!(
            grade("NVIDIA GeForce RTX 4080 Laptop GPU", d, MANY),
            Tier::High
        );
        assert_eq!(
            grade("NVIDIA GeForce RTX 3060 Laptop GPU", d, MANY),
            Tier::Medium
        );
        assert_eq!(grade("AMD Radeon RX 6800M", d, MANY), Tier::High);
        assert_eq!(grade("AMD Radeon RX 7600S", d, MANY), Tier::Medium);
        assert_eq!(grade("NVIDIA GeForce GTX 965M", d, MANY), Tier::Low);
        // The floor: a mobile Low is still Low, not the no-GPU rung.
        assert_eq!(
            grade("NVIDIA GeForce GTX 1050 with Max-Q Design", d, MANY),
            Tier::Low
        );
        // "SUPER" and "Series" are not suffixes on the model number.
        assert_eq!(grade("NVIDIA GeForce RTX 4070 SUPER", d, MANY), Tier::Ultra);
    }

    #[test]
    fn an_unknown_name_falls_to_its_device_type() {
        let name = "Some Future Card 12000";
        assert_eq!(grade(name, DeviceType::DiscreteGpu, MANY), Tier::High);
        assert_eq!(grade(name, DeviceType::IntegratedGpu, MANY), Tier::Low);
        assert_eq!(grade(name, DeviceType::VirtualGpu, MANY), Tier::Low);
        assert_eq!(grade(name, DeviceType::Cpu, MANY), Tier::Classic);
        assert_eq!(grade(name, DeviceType::Other, MANY), Tier::Medium);
    }

    #[test]
    fn a_small_cpu_caps_the_grade_at_medium() {
        let d = DeviceType::DiscreteGpu;
        assert_eq!(grade("NVIDIA GeForce RTX 4090", d, 4), Tier::Medium);
        assert_eq!(grade("NVIDIA GeForce RTX 4090", d, 6), Tier::Ultra);
        // A cap, not a floor.
        assert_eq!(grade("NVIDIA GeForce GTX 1050", d, 2), Tier::Low);
    }

    #[test]
    fn every_grade_names_a_rung_of_the_ladder() {
        for t in [
            Tier::Classic,
            Tier::Low,
            Tier::Medium,
            Tier::High,
            Tier::Ultra,
        ] {
            assert!(
                crate::cvars::GRAPHICS_PRESET_NAMES.contains(&t.rung()),
                "{t:?}"
            );
        }
    }
}
