//! On-disk index: a header, a section table, then plain arrays. Reading is a memory map plus casts.
use bytemuck::{Pod, Zeroable, cast_slice, pod_read_unaligned, try_cast_slice};
use std::{fs::File, io::Write, path::Path};

const MAGIC: u64 = u64::from_le_bytes(*b"MAP2LOG5");
const SECTIONS: usize = 14;
const HEADER: usize = 8 + SECTIONS * 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Meta {
    pub west: i32,
    pub south: i32,
    pub east: i32,
    pub north: i32,
    pub cell_lat: i32,
    pub cell_lon: i32,
    pub cols: u32,
    pub rows: u32,
    pub area: u32,
    /// Fastest car speed in the graph, which keeps the A* estimate admissible.
    pub max_kmh: u32,
}

/// String fields are offsets into the string section; 0 is the empty string.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Place {
    pub osm: u64, // osm id << 2 | 0 node, 1 way, 2 relation
    pub lat: i32,
    pub lon: i32,
    pub name: u32,
    pub name_en: u32,
    pub name_ru: u32,
    pub name_kk: u32,
    pub category: u32,
    pub address: u32,
    pub phone: u32,
    pub hours: u32,
    pub website: u32,
    pub rank: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, PartialEq, Debug)]
pub struct Pt {
    pub lat: i32,
    pub lon: i32,
}

pub const CAR: u8 = 1;
pub const BIKE: u8 = 2;
pub const FOOT: u8 = 4;
pub const MODES: u8 = 7;
pub const REVERSED: u8 = 8;
pub const ROUNDABOUT: u8 = 16;
pub const STEPS: u8 = 32;
/// Some turns off the end of this piece are banned for cars; see `Index::bans`.
pub const LIMITED: u8 = 64;
/// Cars may use this piece only to reach something on it, not to pass through.
pub const LOCAL: u8 = 128;

pub const LANDMARKS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Edge {
    pub to: u32,
    pub len_cm: u32,
    pub name: u32,
    pub geom: u32,
    pub geom_n: u16,
    pub flags: u8,
    pub kmh: u8,
    pub signals: u32,
}

impl Edge {
    /// Same shape, other direction. Callers also compare end nodes.
    pub fn is_reverse_of(&self, o: &Edge) -> bool {
        (self.geom, self.geom_n, self.len_cm) == (o.geom, o.geom_n, o.len_cm) && (self.flags ^ o.flags) & REVERSED != 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Token {
    pub text: u32,
    pub posts: u32,
}

/// Everything the importer produces, in section order.
pub struct Build {
    pub meta: Meta,
    pub strings: Vec<u8>,
    pub places: Vec<Place>,
    pub place_cells: Vec<u32>,
    pub tokens: Vec<Token>,
    pub posts: Vec<u32>,
    pub nodes: Vec<Pt>,
    pub first_out: Vec<u32>,
    pub edges: Vec<Edge>,
    pub geom: Vec<Pt>,
    pub edge_cells: Vec<u32>,
    pub cell_edges: Vec<u32>,
    /// Banned car turns as (from piece, to piece), sorted.
    pub bans: Vec<[u32; 2]>,
    /// The same through a middle piece: (from, middle, to), sorted.
    pub long_bans: Vec<[u32; 3]>,
    /// Car times between every junction and a few landmarks; see `route::landmarks`.
    pub landmarks: Vec<[u32; 2 * LANDMARKS]>,
}

impl Build {
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let meta = [self.meta];
        let mut head: Vec<u8> = cast_slice(&meta).to_vec();
        head.extend(&self.strings);
        // meta and strings share section 0 so that it stays 8-aligned at its start
        let sections: [&[u8]; SECTIONS] = [
            &head,
            cast_slice(&self.places),
            cast_slice(&self.place_cells),
            cast_slice(&self.tokens),
            cast_slice(&self.posts),
            cast_slice(&self.nodes),
            cast_slice(&self.first_out),
            cast_slice(&self.edges),
            cast_slice(&self.geom),
            cast_slice(&self.edge_cells),
            cast_slice(&self.cell_edges),
            cast_slice(&self.bans),
            cast_slice(&self.long_bans),
            cast_slice(&self.landmarks),
        ];
        let mut out = MAGIC.to_le_bytes().to_vec();
        let mut at = HEADER;
        for s in &sections {
            out.extend((at as u64).to_le_bytes());
            out.extend((s.len() as u64).to_le_bytes());
            at = (at + s.len()).next_multiple_of(8);
        }
        for s in &sections {
            out.extend_from_slice(s);
            out.resize(out.len().next_multiple_of(8), 0);
        }
        // Rename so a running server keeps its old, intact mapping.
        let tmp = path.with_extension("tmp");
        let mut f = File::create(&tmp)?;
        f.write_all(&out)?;
        f.sync_all()?;
        std::fs::rename(tmp, path)
    }
}

pub struct Index {
    map: memmap2::Mmap,
    sections: [(usize, usize); SECTIONS],
    pub meta: Meta,
}

macro_rules! section {
    ($name:ident, $n:expr, $t:ty) => {
        pub fn $name(&self) -> &[$t] {
            let (at, len) = self.sections[$n];
            cast_slice(&self.map[at..at + len])
        }
    };
}

impl Index {
    pub fn open(path: &Path) -> Result<Index, String> {
        let bad = || format!("{} is not a map2log index; run `map2log import` again", path.display());
        let file = File::open(path)
            .map_err(|e| format!("cannot open {}: {e}; run `map2log import` first", path.display()))?;
        // SAFETY: the importer replaces the file by rename and never edits it in place.
        let map = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| e.to_string())?;
        if map.len() < HEADER || map[..8] != MAGIC.to_le_bytes() {
            return Err(bad());
        }
        let mut sections = [(0, 0); SECTIONS];
        for (i, s) in sections.iter_mut().enumerate() {
            let word = |k: usize| pod_read_unaligned::<u64>(&map[8 + i * 16 + k..][..8]) as usize;
            *s = (word(0), word(8));
            if s.0 % 8 != 0 || s.0.checked_add(s.1).is_none_or(|end| end > map.len()) {
                return Err(bad());
            }
        }
        let head = map[sections[0].0..].get(..size_of::<Meta>()).ok_or_else(bad)?;
        let meta = try_cast_slice::<u8, Meta>(head).map_err(|_| bad())?[0];
        Ok(Index { map, sections, meta })
    }

    section!(places, 1, Place);
    section!(place_cells, 2, u32);
    section!(tokens, 3, Token);
    section!(posts, 4, u32);
    section!(nodes, 5, Pt);
    section!(first_out, 6, u32);
    section!(edges, 7, Edge);
    section!(geom, 8, Pt);
    section!(edge_cells, 9, u32);
    section!(cell_edges, 10, u32);
    section!(bans, 11, [u32; 2]);
    section!(long_bans, 12, [u32; 3]);
    section!(landmarks, 13, [u32; 2 * LANDMARKS]);

    pub fn str(&self, off: u32) -> &str {
        let (at, len) = self.sections[0];
        let s = &self.map[at + size_of::<Meta>()..at + len][off as usize..];
        let n = u32::from_le_bytes(s[..4].try_into().unwrap()) as usize;
        std::str::from_utf8(&s[4..4 + n]).unwrap_or("")
    }

    pub fn out(&self, node: u32) -> std::ops::Range<usize> {
        let f = self.first_out();
        f[node as usize] as usize..f[node as usize + 1] as usize
    }

    pub fn edge_from(&self, edge: u32) -> u32 {
        self.first_out().partition_point(|&f| f <= edge) as u32 - 1
    }

    /// The same road piece in the other direction, if it exists.
    pub fn twin(&self, edge: u32) -> Option<u32> {
        let e = self.edges()[edge as usize];
        let from = self.edge_from(edge);
        self.out(e.to)
            .find(|&i| {
                let o = self.edges()[i];
                i as u32 != edge
                    && o.to == from
                    && o.is_reverse_of(&e)
            })
            .map(|i| i as u32)
    }

    pub fn edge_points(&self, edge: u32) -> Vec<Pt> {
        let e = self.edges()[edge as usize];
        let mid = &self.geom()[e.geom as usize..][..e.geom_n as usize];
        let mut v = Vec::with_capacity(mid.len() + 2);
        v.push(self.nodes()[self.edge_from(edge) as usize]);
        if e.flags & REVERSED != 0 {
            v.extend(mid.iter().rev());
        } else {
            v.extend(mid);
        }
        v.push(self.nodes()[e.to as usize]);
        v
    }

    /// Visits grid cells in rings around `p`, until `visit` returns a best distance
    /// that no farther ring can beat, or `max_m` is reached.
    pub fn rings(&self, p: Pt, max_m: f64, mut visit: impl FnMut(usize) -> f64) {
        let m = &self.meta;
        let (cx, cy) = m.cell(p);
        let (cx, cy) = (cx as i64, cy as i64);
        let cell_m = m.cell_lat as f64 * 1e-7 * M_PER_DEG;
        let mut best = max_m;
        for r in 0..=(max_m / cell_m).ceil() as i64 + 1 {
            if (r - 1) as f64 * cell_m > best {
                break;
            }
            for y in cy - r..=cy + r {
                let step = if (y - cy).abs() == r { 1 } else { (2 * r).max(1) };
                for x in (cx - r..=cx + r).step_by(step as usize) {
                    if (0..m.cols as i64).contains(&x) && (0..m.rows as i64).contains(&y) {
                        best = best.min(visit((y * m.cols as i64 + x) as usize));
                    }
                }
            }
        }
    }
}

impl Meta {
    pub fn cell(&self, p: Pt) -> (u32, u32) {
        let x = (p.lon as i64 - self.west as i64).max(0) / self.cell_lon as i64;
        let y = (p.lat as i64 - self.south as i64).max(0) / self.cell_lat as i64;
        ((x as u32).min(self.cols - 1), (y as u32).min(self.rows - 1))
    }
    pub fn cell_id(&self, p: Pt) -> u32 {
        let (x, y) = self.cell(p);
        y * self.cols + x
    }
    pub fn contains(&self, p: Pt) -> bool {
        (self.west..=self.east).contains(&p.lon) && (self.south..=self.north).contains(&p.lat)
    }
}

pub const M_PER_DEG: f64 = 111_195.0;

impl Pt {
    pub fn new(lat: f64, lon: f64) -> Pt {
        Pt { lat: (lat * 1e7).round() as i32, lon: (lon * 1e7).round() as i32 }
    }
    pub fn lat(self) -> f64 {
        self.lat as f64 / 1e7
    }
    pub fn lon(self) -> f64 {
        self.lon as f64 / 1e7
    }
    /// Offset to `o` in metres (east, north). Flat-earth, fine at city scale.
    pub fn delta(self, o: Pt) -> (f64, f64) {
        let k = ((self.lat() + o.lat()) / 2.0).to_radians().cos();
        (
            (o.lon as i64 - self.lon as i64) as f64 * 1e-7 * M_PER_DEG * k,
            (o.lat as i64 - self.lat as i64) as f64 * 1e-7 * M_PER_DEG,
        )
    }
    pub fn dist(self, o: Pt) -> f64 {
        let (x, y) = self.delta(o);
        x.hypot(y)
    }
    pub fn bearing(self, o: Pt) -> f64 {
        let (x, y) = self.delta(o);
        x.atan2(y).to_degrees()
    }
}

/// Closest point to `p` on a polyline: (distance m, metres along the line, point, segment index).
pub fn project(p: Pt, line: &[Pt]) -> (f64, f64, Pt, usize) {
    let mut best = (f64::MAX, 0.0, line[0], 0);
    let mut along = 0.0;
    for (i, w) in line.windows(2).enumerate() {
        let (dx, dy) = w[0].delta(w[1]);
        let (px, py) = w[0].delta(p);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { ((px * dx + py * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let d = (px - t * dx).hypot(py - t * dy);
        let len = len2.sqrt();
        if d < best.0 {
            let q = Pt {
                lat: w[0].lat + ((w[1].lat - w[0].lat) as f64 * t) as i32,
                lon: w[0].lon + ((w[1].lon - w[0].lon) as f64 * t) as i32,
            };
            best = (d, along + t * len, q, i);
        }
        along += len;
    }
    best
}
