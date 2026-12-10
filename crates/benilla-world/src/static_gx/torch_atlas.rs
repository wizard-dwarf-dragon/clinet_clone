//! MODERN (lighting, step B2): the light-shadow ATLAS allocator.
//!
//! Every shadowed light owns six square cube faces somewhere in the static atlas pages (each
//! [`ATLAS_PAGE`]² texels of one `Depth32` array layer). A face's edge is a power of two from
//! [`FACE_MIN`] to [`FACE_MAX`], chosen by how much of the screen the light covers. Squares are
//! handed out by a quadtree BUDDY allocator: a free block is split into four children until it is
//! the requested size, and four free siblings merge back into their parent, so the atlas does not
//! fragment as lights come, go and change size. Every face position is a multiple of
//! [`ATLAS_UNIT`], which is what lets the receivers' table store it in 7+7 bits.

use std::collections::BTreeSet;

/// One atlas page's edge (texels).
pub const ATLAS_PAGE: u32 = 4096;
/// The smallest face edge, and the unit face positions are stored in.
pub const ATLAS_UNIT: u32 = 64;
/// The face edges a light may get.
pub const FACE_MIN: u16 = 64;
pub const FACE_MAX: u16 = 1024;
/// Quadtree levels: level 0 is a whole page, the last is [`FACE_MIN`].
const LEVELS: usize = (ATLAS_PAGE / ATLAS_UNIT).trailing_zeros() as usize + 1;

/// Where one face sits: atlas page (array layer) and its top-left texel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FaceLoc {
    pub page: u8,
    pub x: u16,
    pub y: u16,
}

impl FaceLoc {
    /// The receivers' packed form: `x/unit | y/unit << 7 | page << 14`.
    pub fn packed(&self) -> u32 {
        (u32::from(self.x) / ATLAS_UNIT)
            | ((u32::from(self.y) / ATLAS_UNIT) << 7)
            | (u32::from(self.page) << 14)
    }
}

/// A light's six faces, all of one edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CubeAlloc {
    pub edge: u16,
    pub faces: [FaceLoc; 6],
}

/// The buddy allocator over `pages` atlas pages.
pub struct Atlas {
    /// Free blocks per level, ordered so allocation is deterministic.
    free: Vec<BTreeSet<FaceLoc>>,
}

fn level_of(edge: u16) -> usize {
    (ATLAS_PAGE / u32::from(edge)).trailing_zeros() as usize
}

fn edge_of(level: usize) -> u16 {
    (ATLAS_PAGE >> level) as u16
}

/// A valid face edge: a power of two clamped to [`FACE_MIN`]..=[`FACE_MAX`] (0 stays 0).
pub fn face_edge(edge: u16) -> u16 {
    if edge == 0 {
        return 0;
    }
    let e = edge.clamp(FACE_MIN, FACE_MAX);
    // Round down to a power of two.
    1 << (15 - e.leading_zeros())
}

impl Atlas {
    pub fn new(pages: u8) -> Self {
        let mut free = vec![BTreeSet::new(); LEVELS];
        for page in 0..pages {
            free[0].insert(FaceLoc { page, x: 0, y: 0 });
        }
        Self { free }
    }

    /// One square of `edge` (a valid face edge), or `None` when no block that large is free.
    fn alloc_face(&mut self, edge: u16) -> Option<FaceLoc> {
        let want = level_of(edge);
        let from = (0..=want).rev().find(|l| !self.free[*l].is_empty())?;
        let block = self.free[from].pop_first()?;
        for level in from..want {
            let child = edge_of(level + 1);
            let FaceLoc { page, x, y } = block;
            self.free[level + 1].insert(FaceLoc {
                page,
                x: x + child,
                y,
            });
            self.free[level + 1].insert(FaceLoc {
                page,
                x,
                y: y + child,
            });
            self.free[level + 1].insert(FaceLoc {
                page,
                x: x + child,
                y: y + child,
            });
        }
        Some(block)
    }

    /// Give one square back, merging it with its free siblings as far up as they go.
    fn free_face(&mut self, mut at: FaceLoc, edge: u16) {
        let mut level = level_of(edge);
        while level > 0 {
            let parent = edge_of(level - 1);
            let child = edge_of(level);
            let (px, py) = (at.x - at.x % parent, at.y - at.y % parent);
            let siblings: Vec<FaceLoc> = [(0, 0), (child, 0), (0, child), (child, child)]
                .into_iter()
                .map(|(dx, dy)| FaceLoc {
                    page: at.page,
                    x: px + dx,
                    y: py + dy,
                })
                .filter(|s| *s != at)
                .collect();
            if !siblings.iter().all(|s| self.free[level].contains(s)) {
                break;
            }
            for s in &siblings {
                self.free[level].remove(s);
            }
            at = FaceLoc {
                page: at.page,
                x: px,
                y: py,
            };
            level -= 1;
        }
        self.free[level].insert(at);
    }

    /// Six faces of `edge`, or of the largest smaller edge that fits (down to [`FACE_MIN`]);
    /// `None` when not even that does.
    pub fn alloc_cube(&mut self, edge: u16) -> Option<CubeAlloc> {
        let mut edge = face_edge(edge);
        while edge >= FACE_MIN {
            let mut faces = Vec::with_capacity(6);
            for _ in 0..6 {
                match self.alloc_face(edge) {
                    Some(f) => faces.push(f),
                    None => break,
                }
            }
            if faces.len() == 6 {
                return Some(CubeAlloc {
                    edge,
                    faces: [faces[0], faces[1], faces[2], faces[3], faces[4], faces[5]],
                });
            }
            for f in faces {
                self.free_face(f, edge);
            }
            edge /= 2;
        }
        None
    }

    pub fn free_cube(&mut self, cube: CubeAlloc) {
        for f in cube.faces {
            self.free_face(f, cube.edge);
        }
    }

    /// Free texels, for the trace.
    pub fn free_texels(&self) -> u64 {
        self.free
            .iter()
            .enumerate()
            .map(|(l, set)| set.len() as u64 * u64::from(edge_of(l)).pow(2))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_round_down_to_powers_of_two_in_range() {
        assert_eq!(face_edge(0), 0);
        assert_eq!(face_edge(10), 64);
        assert_eq!(face_edge(700), 512);
        assert_eq!(face_edge(1024), 1024);
        assert_eq!(face_edge(5000), 1024);
    }

    #[test]
    fn cubes_come_back_whole_and_the_atlas_merges_to_full_pages() {
        let mut atlas = Atlas::new(2);
        let full = atlas.free_texels();
        let cubes: Vec<CubeAlloc> = [1024, 64, 512, 256, 128, 1024, 64]
            .into_iter()
            .map(|e| atlas.alloc_cube(e).expect("fits"))
            .collect();
        let used: u64 = cubes.iter().map(|c| 6 * u64::from(c.edge).pow(2)).sum();
        assert_eq!(atlas.free_texels(), full - used);
        // No two faces overlap.
        let mut rects: Vec<(u8, u16, u16, u16)> = Vec::new();
        for c in &cubes {
            for f in c.faces {
                for (p, x, y, e) in &rects {
                    let apart = *p != f.page
                        || f.x >= x + e
                        || *x >= f.x + c.edge
                        || f.y >= y + e
                        || *y >= f.y + c.edge;
                    assert!(apart, "{f:?} overlaps");
                }
                rects.push((f.page, f.x, f.y, c.edge));
            }
        }
        for c in cubes {
            atlas.free_cube(c);
        }
        assert_eq!(atlas.free_texels(), full);
        assert_eq!(atlas.free[0].len(), 2, "every page merged back whole");
    }

    #[test]
    fn a_full_atlas_shrinks_the_cube_then_refuses() {
        // One page holds 16 faces of 1024: two cubes of six, then four faces are left.
        let mut atlas = Atlas::new(1);
        assert_eq!(atlas.alloc_cube(1024).unwrap().edge, 1024);
        assert_eq!(atlas.alloc_cube(1024).unwrap().edge, 1024);
        // Four 1024 blocks remain: a third 1024 cube does not fit, a 512 cube does.
        assert_eq!(atlas.alloc_cube(1024).unwrap().edge, 512);
        let mut n = 0;
        while atlas.alloc_cube(64).is_some() {
            n += 1;
        }
        assert!(n > 0 && atlas.alloc_cube(64).is_none());
    }

    #[test]
    fn packed_locations_fit_their_bits() {
        let f = FaceLoc {
            page: 3,
            x: 4032,
            y: 64,
        };
        assert_eq!(f.packed() & 127, 63);
        assert_eq!((f.packed() >> 7) & 127, 1);
        assert_eq!(f.packed() >> 14, 3);
    }
}
