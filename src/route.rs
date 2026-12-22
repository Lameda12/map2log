//! Shortest paths over the road graph, with live reports applied to edge costs.
//!
//! The search is ALT: A* whose estimate of the remaining time comes from landmarks and the
//! triangle inequality. Reports and turn bans only ever add time, so times measured on the
//! empty map stay a valid lower bound and the answer is exactly what Dijkstra would give.
use crate::index::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// What active reports do to one directed road piece. Only cars are affected.
#[derive(Clone, Copy, Default)]
pub struct Effect {
    pub closed: bool,
    pub add_ms: u32,
    pub jam_kmh: Option<u8>,
}
pub type Effects = HashMap<u32, Effect>;

const SIGNAL_MS: u32 = 12_000;
/// Charged for turning into a local-access street, so it is used only at the ends of a trip.
/// It steers the choice of road and is never part of the reported time.
pub const LOCAL_MS: u32 = 900_000;

pub fn free_ms(e: &Edge, mode: u8) -> u32 {
    let kmh = match mode {
        CAR => e.kmh as f64,
        BIKE => 15.0,
        _ if e.flags & STEPS != 0 => 2.4,
        _ => 4.8,
    };
    let lights = if mode == CAR { e.signals * SIGNAL_MS } else { 0 };
    (e.len_cm as f64 * 36.0 / kmh) as u32 + lights
}

/// What choosing this road piece costs: its time, and for cars a little for its length, because
/// drivers do not take a road twice as long to save a minute. Never part of the reported time.
/// 80 ms per metre fits real New York taxi trips best (docs/DESIGN.md has the numbers).
const LENGTH_MS_PER_M: u32 = 80;
pub fn choice_ms(e: &Edge, mode: u8) -> u32 {
    free_ms(e, mode) + if mode == CAR { (e.len_cm as u64 * LENGTH_MS_PER_M as u64 / 100) as u32 } else { 0 }
}

pub fn delay_ms(e: &Edge, fx: &Effect) -> u32 {
    let slow = fx.jam_kmh.map_or(0, |k| {
        ((e.len_cm as f64 * 36.0 / k.max(1) as f64) as u32).saturating_sub((e.len_cm as f64 * 36.0 / e.kmh as f64) as u32)
    });
    slow + fx.add_ms
}

/// A point on the network: a directed road piece and how far along it (0 to 1).
pub struct Snap {
    pub at: Pt,
    pub off_m: f64,
    pub on: Vec<(u32, f64)>,
}

pub fn snap(ix: &Index, p: Pt, mode: u8, max_m: f64, fx: &Effects) -> Option<Snap> {
    let mut best: Option<(f64, f64, Pt, u32)> = None;
    let usable = |i: u32| {
        ix.edges()[i as usize].flags & mode != 0 && !(mode == CAR && fx.get(&i).is_some_and(|f| f.closed))
    };
    ix.rings(p, max_m, |cell| {
        let range = ix.edge_cells()[cell] as usize..ix.edge_cells()[cell + 1] as usize;
        for &i in &ix.cell_edges()[range] {
            let (d, along, at, _) = project(p, &ix.edge_points(i));
            if d <= max_m
                && best.is_none_or(|b| d < b.0)
                && (usable(i) || ix.twin(i).is_some_and(usable))
            {
                let len = ix.edges()[i as usize].len_cm.max(1) as f64 / 100.0;
                best = Some((d, (along / len).min(1.0), at, i));
            }
        }
        best.map_or(max_m, |b| b.0)
    });
    let (off_m, t, at, i) = best?;
    let mut on = Vec::new();
    if usable(i) {
        on.push((i, t));
    }
    if let Some(j) = ix.twin(i).filter(|&j| usable(j)) {
        on.push((j, 1.0 - t));
    }
    Some(Snap { at, off_m, on })
}

/// The least time from a junction to the goal, from both their times to and from the landmarks.
fn at_least(here: &[u32; 2 * LANDMARKS], goal: &[u32; 2 * LANDMARKS]) -> u32 {
    (0..LANDMARKS)
        .map(|k| {
            let (to, from) = (k, k + LANDMARKS);
            here[to].saturating_sub(goal[to]).max(goal[from].saturating_sub(here[from]))
        })
        .max()
        .unwrap()
}

/// For every junction, the least `choice_ms` to each landmark, then from each landmark.
/// Landmarks are picked one by one, each as far as possible from those before it, which puts
/// them around the edge of the map where they give the best estimates.
pub fn landmarks(nodes: usize, first_out: &[u32], edges: &[Edge]) -> Vec<[u32; 2 * LANDMARKS]> {
    let cars = || {
        (0..nodes as u32)
            .flat_map(|a| (first_out[a as usize]..first_out[a as usize + 1]).map(move |i| (a, edges[i as usize])))
            .filter(|(_, e)| e.flags & CAR != 0)
    };
    // One pass over a sorted list per direction: (from, to, ms).
    let mut links: [Vec<(u32, u32, u32)>; 2] = [
        cars().map(|(a, e)| (e.to, a, choice_ms(&e, CAR))).collect(),
        cars().map(|(a, e)| (a, e.to, choice_ms(&e, CAR))).collect(),
    ];
    links.iter_mut().for_each(|l| l.sort_unstable());
    let times = |links: &[(u32, u32, u32)], from: u32| {
        let mut best = vec![u32::MAX; nodes];
        best[from as usize] = 0;
        let mut heap = BinaryHeap::from([Reverse((0, from))]);
        while let Some(Reverse((c, at))) = heap.pop() {
            if c > best[at as usize] {
                continue;
            }
            for &(_, to, ms) in links[links.partition_point(|l| l.0 < at)..].iter().take_while(|l| l.0 == at) {
                if c + ms < best[to as usize] {
                    best[to as usize] = c + ms;
                    heap.push(Reverse((c + ms, to)));
                }
            }
        }
        best
    };
    let mut table = vec![[u32::MAX; 2 * LANDMARKS]; nodes];
    let Some(&(any, ..)) = links[1].first() else { return table };
    // The first landmark is the junction farthest from an arbitrary one.
    let mut near = times(&links[1], any);
    for k in 0..LANDMARKS {
        let far = (0..nodes).filter(|&n| near[n] != u32::MAX).max_by_key(|&n| near[n]).unwrap_or(any as usize) as u32;
        let (to, from) = std::thread::scope(|s| {
            let to = s.spawn(|| times(&links[0], far));
            let from = times(&links[1], far);
            (to.join().unwrap(), from)
        });
        for n in 0..nodes {
            (table[n][k], table[n][k + LANDMARKS]) = (to[n], from[n]);
            let both = to[n].saturating_add(from[n]);
            near[n] = if k == 0 { both } else { near[n].min(both) };
        }
    }
    table
}

pub struct Leg {
    pub edge: u32,
    pub from: f64,
    pub to: f64,
}

pub struct Path {
    pub legs: Vec<Leg>,
    pub ms: u64,
    pub delay_ms: u64,
}

pub fn route(ix: &Index, a: &Snap, b: &Snap, mode: u8, fx: &Effects, avoid: bool) -> Option<Path> {
    let edges = ix.edges();
    let effect = |i: u32| if mode == CAR { fx.get(&i) } else { None };
    // Cost used for choosing the road; None when it is closed.
    let cost = |i: u32| -> Option<u32> {
        let e = &edges[i as usize];
        let base = choice_ms(e, mode);
        match effect(i) {
            Some(f) if avoid && f.closed => None,
            Some(f) if avoid => Some(base + delay_ms(e, f)),
            _ => Some(base),
        }
    };
    let part = |i: u32, share: f64| cost(i).map(|c| (c as f64 * share) as u32);
    let top = match mode {
        CAR => ix.meta.max_kmh as f64,
        BIKE => 15.0,
        _ => 4.8,
    };
    let ms_per_m = (3600.0 / top + if mode == CAR { LENGTH_MS_PER_M as f64 } else { 0.0 }) * 0.999;
    // Where the last piece starts, what driving it costs, and whether it is a local street.
    let is_local = |i: u32| mode == CAR && edges[i as usize].flags & LOCAL != 0;
    let goals: Vec<([u32; 2 * LANDMARKS], u32, bool)> = b
        .on
        .iter()
        .filter(|_| mode == CAR)
        .filter_map(|&(j, t)| Some((ix.landmarks()[ix.edge_from(j) as usize], part(j, t)?, is_local(j))))
        .collect();
    let ahead = |i: u32| {
        let n = edges[i as usize].to;
        let straight = (ix.nodes()[n as usize].dist(b.at) * ms_per_m) as u32;
        let marks = goals
            .iter()
            .map(|(goal, end, local)| {
                // Turning into the goal's local street is still to be paid for.
                let enter = if *local && !is_local(i) { LOCAL_MS } else { 0 };
                at_least(&ix.landmarks()[n as usize], goal) + end + enter
            })
            .min();
        straight.max(marks.unwrap_or(0))
    };

    // Labels sit on road pieces, not junctions, because which turns are allowed depends on
    // the road you arrive by. A piece in the middle of a longer ban also gets one label per
    // banned way into it, numbered after the pieces by its first entry in `long_bans`.
    // `seen[i]` is the cost at the end of piece i, plus 1, so untouched zero pages are never
    // paid for.
    let long = ix.long_bans();
    let count = edges.len() as u32;
    let piece = |s: u32| if s < count { s } else { long[(s - count) as usize][1] };
    let label = |from: u32, i: u32| {
        if mode != CAR || edges[i as usize].flags & LIMITED == 0 {
            return i;
        }
        let k = long.partition_point(|b| b[..2] < [from, i][..]);
        if long.get(k).is_some_and(|b| b[..2] == [from, i]) { count + k as u32 } else { i }
    };
    let mut seen = vec![0u32; edges.len() + long.len()];
    let mut came = vec![0u32; seen.len()];
    let mut heap = BinaryHeap::new();
    const START: u32 = u32::MAX;

    let mut best = u32::MAX;
    let mut last: Option<(Option<u32>, u32, f64)> = None; // (label before, final piece, end share)
    let mut direct_from = 0.0;
    for &(i, t) in &a.on {
        for &(j, u) in &b.on {
            if i == j
                && u >= t
                && let Some(c) = part(i, u - t)
                && c < best
            {
                (best, last, direct_from) = (c, Some((None, j, u)), t);
            }
        }
        if let Some(c) = part(i, 1.0 - t) {
            seen[i as usize] = c + 1;
            came[i as usize] = START;
            heap.push(Reverse((c + ahead(i), c, i)));
        }
    }
    while let Some(Reverse((guess, c, state))) = heap.pop() {
        if guess >= best {
            break;
        }
        if c + 1 > seen[state as usize] {
            continue;
        }
        let at = piece(state);
        let here = &edges[at as usize];
        let next = || ix.out(here.to).map(|i| i as u32).filter(|&i| edges[i as usize].flags & mode != 0);
        let back = |i: u32| edges[i as usize].is_reverse_of(here) && edges[i as usize].to == ix.edge_from(at);
        // Turning around on the spot is only for dead ends, including those a closure makes.
        // A signed no-U-turn still holds there.
        let limited = mode == CAR && here.flags & LIMITED != 0;
        let banned = |i: u32| {
            limited
                && (ix.bans().binary_search(&[at, i]).is_ok()
                    || state >= count && long.binary_search(&[long[(state - count) as usize][0], at, i]).is_ok())
        };
        let stuck = next().all(|i| back(i) || banned(i) || cost(i).is_none());
        for i in next() {
            if (!stuck && back(i)) || banned(i) {
                continue;
            }
            let enter = is_local(i) && !is_local(at);
            let c = c + if enter { LOCAL_MS } else { 0 };
            for &(j, t) in &b.on {
                if j == i
                    && let Some(p) = part(i, t)
                    && c + p < best
                {
                    (best, last) = (c + p, Some((Some(state), i, t)));
                }
            }
            let Some(w) = cost(i) else { continue };
            let d = c + w;
            let to = label(at, i);
            let s = &mut seen[to as usize];
            if *s == 0 || d + 1 < *s {
                *s = d + 1;
                came[to as usize] = state;
                heap.push(Reverse((d + ahead(i), d, to)));
            }
        }
    }

    let (before, end, share) = last?;
    let mut legs = Vec::new();
    match before {
        None => legs.push(Leg { edge: end, from: direct_from, to: share }),
        Some(mut i) => {
            legs.push(Leg { edge: end, from: 0.0, to: share });
            while came[i as usize] != START {
                legs.push(Leg { edge: piece(i), from: 0.0, to: 1.0 });
                i = came[i as usize];
            }
            let from = a.on.iter().find(|s| s.0 == i).map_or(0.0, |s| s.1);
            legs.push(Leg { edge: i, from, to: 1.0 });
            legs.reverse();
        }
    }
    let (mut ms, mut late) = (0.0, 0.0);
    for l in &legs {
        let e = &edges[l.edge as usize];
        let d = effect(l.edge).map_or(0, |f| delay_ms(e, f)) as f64 * (l.to - l.from);
        ms += free_ms(e, mode) as f64 * (l.to - l.from) + d;
        late += d;
    }
    Some(Path { legs, ms: ms as u64, delay_ms: late as u64 })
}

/// The points of one leg, cut to the part that is travelled.
pub fn leg_points(ix: &Index, l: &Leg) -> Vec<Pt> {
    let line = ix.edge_points(l.edge);
    if l.from <= 0.0 && l.to >= 1.0 {
        return line;
    }
    let total: f64 = line.windows(2).map(|w| w[0].dist(w[1])).sum();
    let (from, to) = (l.from * total, l.to * total);
    let mut out = Vec::new();
    let mut at = 0.0;
    for w in line.windows(2) {
        let len = w[0].dist(w[1]);
        let on = |m: f64| {
            let t = if len > 0.0 { ((m - at) / len).clamp(0.0, 1.0) } else { 0.0 };
            Pt {
                lat: w[0].lat + ((w[1].lat - w[0].lat) as f64 * t) as i32,
                lon: w[0].lon + ((w[1].lon - w[0].lon) as f64 * t) as i32,
            }
        };
        if at + len >= from && at <= to {
            if out.is_empty() {
                out.push(on(from));
            }
            out.push(on(to));
        }
        at += len;
    }
    if out.len() < 2 {
        out = vec![line[line.len() - 1]; 2];
    }
    out
}

pub struct Step {
    pub maneuver: &'static str,
    pub exit: u32,
    pub road: u32,
    pub at: Pt,
    pub dist_m: f64,
    pub ms: f64,
}

fn turn(degrees: f64) -> &'static str {
    let d = (degrees + 540.0).rem_euclid(360.0) - 180.0;
    match (d.abs(), d > 0.0) {
        (0.0..25.0, _) => "straight",
        (25.0..55.0, true) => "slight_right",
        (25.0..55.0, false) => "slight_left",
        (55.0..125.0, true) => "right",
        (55.0..125.0, false) => "left",
        (125.0..165.0, true) => "sharp_right",
        (125.0..165.0, false) => "sharp_left",
        _ => "uturn",
    }
}

pub fn steps(ix: &Index, path: &Path, mode: u8) -> (Vec<Step>, Vec<Pt>) {
    let edges = ix.edges();
    let mut steps: Vec<Step> = Vec::new();
    let mut line: Vec<Pt> = Vec::new();
    let mut heading = 0.0;
    let mut circling = false;
    for l in &path.legs {
        let e = &edges[l.edge as usize];
        let pts = leg_points(ix, l);
        let bearing = pts.windows(2).find(|w| w[0] != w[1]).map_or(heading, |w| w[0].bearing(w[1]));
        let ring = e.flags & ROUNDABOUT != 0 && mode != FOOT;
        let t = turn(bearing - heading);
        let new = |maneuver, exit| Step { maneuver, exit, road: e.name, at: pts[0], dist_m: 0.0, ms: 0.0 };
        match steps.last_mut() {
            None => steps.push(new("depart", 0)),
            Some(_) if ring && !circling => steps.push(new("roundabout", 0)),
            Some(s) if circling && !ring => s.road = e.name, // leaving: name the road taken
            Some(_) if ring => {}
            // An unnamed link straight ahead is not worth an instruction.
            Some(_) if e.name == 0 && t == "straight" => {}
            Some(s) if s.road != e.name || !matches!(t, "straight" | "slight_left" | "slight_right") => {
                steps.push(new(t, 0))
            }
            _ => {}
        }
        let s = steps.last_mut().unwrap();
        if ring && l.to >= 1.0 {
            // Every road leaving the circle that this mode can take is an exit.
            s.exit += ix
                .out(e.to)
                .any(|i| edges[i].flags & mode != 0 && edges[i].flags & ROUNDABOUT == 0) as u32;
        }
        circling = ring;
        s.dist_m += e.len_cm as f64 / 100.0 * (l.to - l.from);
        s.ms += free_ms(e, mode) as f64 * (l.to - l.from);
        if let Some(w) = pts.windows(2).rev().find(|w| w[0] != w[1]) {
            heading = w[0].bearing(w[1]);
        }
        let skip = (line.last() == pts.first()) as usize;
        line.extend(&pts[skip..]);
    }
    if let Some(&at) = line.last() {
        steps.push(Step { maneuver: "arrive", exit: 0, road: 0, at, dist_m: 0.0, ms: 0.0 });
    }
    (steps, line)
}
