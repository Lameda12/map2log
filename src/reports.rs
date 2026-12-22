//! Road reports: an append-only JSON-lines log, replayed into memory. Several processes
//! (HTTP and MCP) can share one file, because each reads the new tail before answering.
use crate::index::*;
use crate::route::{Effect, Effects, snap};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const KINDS: [&str; 6] = ["accident", "jam", "hazard", "roadwork", "police", "closure"];
const MAX_ACTIVE: usize = 5_000;
const MAX_CONFIRMS: u32 = 50;

#[derive(Clone)]
pub struct Report {
    pub id: String,
    pub kind: String,
    pub at: Pt,
    pub note: String,
    pub speed_kmh: Option<u8>,
    pub created: u64,
    pub expires: u64,
    pub confirms: u32,
    pub denies: u32,
    pub road: u32,
    pub edges: Vec<u32>,
}

pub fn default_ttl_min(kind: &str) -> u64 {
    match kind {
        "jam" => 30,
        "accident" | "police" => 60,
        "hazard" => 120,
        "closure" => 12 * 60,
        _ => 7 * 24 * 60, // roadwork
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

// shortcut: the log is never compacted; do it once files reach tens of megabytes.
pub struct Reports {
    path: PathBuf,
    read_to: u64,
    pub active: BTreeMap<String, Report>,
    pub effects: Effects,
}

impl Reports {
    pub fn new(path: PathBuf) -> Self {
        Reports { path, read_to: 0, active: BTreeMap::new(), effects: Effects::new() }
    }

    /// Reads what was appended since last time and drops expired reports.
    pub fn sync(&mut self, ix: &Index) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("cannot read the reports file: {e}");
        let mut changed = false;
        match File::open(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                changed = !self.active.is_empty();
                self.active.clear();
                self.read_to = 0;
            }
            Err(e) => return Err(fail(e)),
            Ok(mut f) => {
                let len = f.metadata().map_err(fail)?.len();
                if len < self.read_to {
                    self.active.clear();
                    self.read_to = 0;
                    changed = true;
                }
                if len > self.read_to {
                    f.seek(SeekFrom::Start(self.read_to)).map_err(fail)?;
                    let mut buf = Vec::new();
                    f.read_to_end(&mut buf).map_err(fail)?;
                    // A half-written last line waits for the next call.
                    let end = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
                    for line in buf[..end].split(|&b| b == b'\n') {
                        if let Ok(v) = serde_json::from_slice::<Value>(line) {
                            self.apply(ix, &v);
                        }
                    }
                    self.read_to += end as u64;
                    changed |= end > 0;
                }
            }
        }
        let (t, before) = (now(), self.active.len());
        self.active.retain(|_, r| r.expires > t);
        if changed || self.active.len() != before {
            self.rebuild(ix);
        }
        Ok(())
    }

    fn apply(&mut self, ix: &Index, v: &Value) -> Option<()> {
        let id = v["id"].as_str()?.to_string();
        let at = v["at"].as_u64()?;
        if v["op"] == "add" {
            let kind = v["kind"].as_str().filter(|k| KINDS.contains(k))?.to_string();
            let p = Pt::new(v["lat"].as_f64()?, v["lon"].as_f64()?);
            // Kept even when past: a later vote in the log may have extended it.
            let expires = v["expires_at"].as_u64()?;
            let (road, edges) = touched(ix, p, &kind);
            let r = Report {
                kind,
                at: p,
                note: v["note"].as_str().unwrap_or("").into(),
                speed_kmh: v["speed_kmh"].as_u64().map(|k| k.clamp(1, 200) as u8),
                created: at,
                expires,
                confirms: 0,
                denies: 0,
                road,
                edges,
                id: id.clone(),
            };
            self.active.insert(id, r);
        } else if let Some(r) = self.active.get_mut(&id).filter(|r| at < r.expires) {
            if v["still_there"].as_bool()? {
                r.confirms += 1;
                r.expires = r.expires.max(at.saturating_add(default_ttl_min(&r.kind) * 60));
            } else {
                r.denies += 1;
                if r.denies >= r.confirms + 2 {
                    self.active.remove(&id);
                }
            }
        }
        Some(())
    }

    fn rebuild(&mut self, ix: &Index) {
        self.effects.clear();
        for r in self.active.values() {
            for &e in &r.edges {
                let f: &mut Effect = self.effects.entry(e).or_default();
                match r.kind.as_str() {
                    "closure" => f.closed = true,
                    "accident" => f.add_ms = f.add_ms.max(180_000),
                    "roadwork" => f.add_ms = f.add_ms.max(60_000),
                    "hazard" => f.add_ms = f.add_ms.max(20_000),
                    "jam" => {
                        let k = r.speed_kmh.unwrap_or(8).min(ix.edges()[e as usize].kmh);
                        f.jam_kmh = Some(f.jam_kmh.map_or(k, |o| o.min(k)));
                    }
                    _ => {}
                }
            }
        }
    }

    fn append(&mut self, ix: &Index, line: Value) -> Result<(), String> {
        // The leading newline keeps a line cut short by a crash from swallowing this one.
        let text = format!("\n{line}\n");
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| format!("cannot save the report: {e}"))?;
        self.sync(ix)
    }

    pub fn add(
        &mut self,
        ix: &Index,
        kind: &str,
        p: Pt,
        note: &str,
        speed_kmh: Option<u64>,
        ttl_min: Option<u64>,
    ) -> Result<Report, String> {
        if self.active.len() >= MAX_ACTIVE {
            return Err("too many active reports; try again when some have expired".into());
        }
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
        let id = format!("r{nanos:x}");
        let t = now();
        let mut v = json!({
            "op": "add", "id": id, "at": t, "kind": kind, "lat": p.lat(), "lon": p.lon(),
            "expires_at": t + ttl_min.unwrap_or(default_ttl_min(kind)) * 60,
        });
        if !note.is_empty() {
            v["note"] = note.into();
        }
        if let Some(k) = speed_kmh {
            v["speed_kmh"] = k.into();
        }
        self.append(ix, v)?;
        self.active.get(&id).cloned().ok_or("the report was not saved".into())
    }

    /// Returns the updated report, or None once enough people said it is gone.
    pub fn vote(&mut self, ix: &Index, id: &str, still_there: bool) -> Result<Option<Report>, String> {
        let r = self.active.get(id).ok_or(format!("no active report with id {id}"))?;
        // Stops a looping agent from growing the log and keeping a report alive forever.
        if still_there && r.confirms >= MAX_CONFIRMS {
            return Ok(Some(r.clone()));
        }
        self.append(ix, json!({"op": "vote", "id": id, "at": now(), "still_there": still_there}))?;
        Ok(self.active.get(id).cloned())
    }
}

/// The road pieces a report changes. A jam spreads 250 m along the same named road.
/// shortcut: both directions of an undivided road are affected; add a heading field if
/// reporters start sending one.
fn touched(ix: &Index, p: Pt, kind: &str) -> (u32, Vec<u32>) {
    let Some(s) = snap(ix, p, CAR, 60.0, &Effects::new()) else { return (0, Vec::new()) };
    let mut edges: Vec<u32> = s.on.iter().map(|e| e.0).collect();
    let road = ix.edges()[edges[0] as usize].name;
    if kind == "jam" && road != 0 {
        ix.rings(p, 250.0, |cell| {
            let range = ix.edge_cells()[cell] as usize..ix.edge_cells()[cell + 1] as usize;
            for &i in &ix.cell_edges()[range] {
                if ix.edges()[i as usize].name == road && project(p, &ix.edge_points(i)).0 <= 250.0 {
                    edges.push(i);
                    edges.extend(ix.twin(i));
                }
            }
            250.0
        });
        edges.sort_unstable();
        edges.dedup();
    }
    (road, edges)
}
