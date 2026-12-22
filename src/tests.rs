//! Routing on a hand-made graph, through the real file format.
use crate::import::{Road, Turn, Via, graph};
use crate::index::*;
use crate::route::{Effect, Effects, route, snap, steps};
use std::collections::HashMap;

const TWO: u8 = MODES;

/// A square block, nodes 0..4 clockwise from the south-west, about 700 m a side:
///   1 - 2
///   |   |
///   0 - 3
/// plus a dead-end street north of 1, where cars can turn around.
fn square(south_fwd: u8, south_back: u8, tag: &str) -> Index {
    square_with(south_fwd, south_back, tag, &[])
}

fn square_with(south_fwd: u8, south_back: u8, tag: &str, turns: &[Turn]) -> Index {
    let pts = [Pt::new(51.10, 71.40), Pt::new(51.1063, 71.40), Pt::new(51.1063, 71.41), Pt::new(51.10, 71.41),
        Pt::new(51.11, 71.40)];
    let road = |a, b, fwd, back| Road { way: a as i64 * 10 + b as i64, nodes: vec![a, b], name: 0, fwd, back, kmh: 36 };
    let roads =
        [road(0, 1, TWO, TWO), road(1, 2, TWO, TWO), road(2, 3, TWO, TWO), road(0, 3, south_fwd, south_back),
        road(1, 4, TWO, TWO)];
    let g = graph(&roads, &pts, |_| false, |_| false, turns);
    let n = g.edges.len() as u32;
    let landmarks = crate::route::landmarks(g.nodes.len(), &g.first_out, &g.edges);
    let sw = Pt::new(51.0, 71.3);
    let ne = Pt::new(51.2, 71.5);
    let meta = Meta {
        west: sw.lon, south: sw.lat, east: ne.lon, north: ne.lat,
        cell_lat: 2_000_000, cell_lon: 2_000_000, cols: 1, rows: 1, area: 0, max_kmh: 36,
    };
    let b = Build {
        meta, strings: vec![0; 4], places: vec![], place_cells: vec![0, 0], tokens: vec![], posts: vec![],
        nodes: g.nodes, first_out: g.first_out, edges: g.edges, geom: g.geom,
        edge_cells: vec![0, n], cell_edges: (0..n).collect(), bans: g.bans, long_bans: g.long_bans, landmarks,
    };
    let path = std::env::temp_dir().join(format!("map2log-{}-{tag}.idx", std::process::id()));
    b.write(&path).unwrap();
    let ix = Index::open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    ix
}

fn metres(ix: &Index, from: (f64, f64), to: (f64, f64), mode: u8, fx: &Effects) -> Option<f64> {
    let a = snap(ix, Pt::new(from.0, from.1), mode, 500.0, fx)?;
    let b = snap(ix, Pt::new(to.0, to.1), mode, 500.0, fx)?;
    let p = route(ix, &a, &b, mode, fx, true)?;
    let (s, line) = steps(ix, &p, mode);
    assert_eq!((s[0].maneuver, s.last().unwrap().maneuver), ("depart", "arrive"));
    let len: f64 = line.windows(2).map(|w| w[0].dist(w[1])).sum();
    let legs: f64 = p.legs.iter().map(|l| ix.edges()[l.edge as usize].len_cm as f64 / 100.0 * (l.to - l.from)).sum();
    assert!((len - legs).abs() < 2.0, "line {len} and legs {legs} disagree");
    Some(len)
}

const WEST: (f64, f64) = (51.0999, 71.402);
const EAST: (f64, f64) = (51.0999, 71.408);

#[test]
fn oneway_is_respected_by_cars_only() {
    let ix = square(TWO, FOOT, "oneway");
    let fx = Effects::new();
    let there = metres(&ix, WEST, EAST, CAR, &fx).unwrap();
    let back = metres(&ix, EAST, WEST, CAR, &fx).unwrap();
    let walk = metres(&ix, EAST, WEST, FOOT, &fx).unwrap();
    assert!((there - 419.0).abs() < 5.0, "{there}");
    assert!(back > 2000.0, "{back}");
    assert!((walk - there).abs() < 5.0, "{walk}");
}

#[test]
fn closure_forces_a_detour() {
    let ix = square(TWO, TWO, "closure");
    let (from, to) = ((51.101, 71.3999), (51.101, 71.4101));
    let open = metres(&ix, from, to, CAR, &Effects::new()).unwrap();
    let mid = snap(&ix, Pt::new(51.10, 71.405), CAR, 100.0, &Effects::new()).unwrap();
    assert_eq!(mid.on.len(), 2);
    let fx: Effects = mid.on.iter().map(|e| (e.0, Effect { closed: true, ..Default::default() })).collect();
    let around = metres(&ix, from, to, CAR, &fx).unwrap();
    assert!(around > open + 500.0, "{open} {around}");
    assert!((metres(&ix, from, to, FOOT, &fx).unwrap() - open).abs() < 1.0);
}

#[test]
fn delay_is_counted_once_and_can_divert() {
    let ix = square(TWO, TWO, "delay");
    let on = |p: (f64, f64)| snap(&ix, Pt::new(p.0, p.1), CAR, 500.0, &Effects::new()).unwrap();
    let (a, b) = (on((51.101, 71.3999)), on((51.101, 71.4101)));
    let mid = on((51.10, 71.405));
    let slow = |ms| -> Effects { mid.on.iter().map(|e| (e.0, Effect { add_ms: ms, ..Default::default() })).collect() };
    let small = route(&ix, &a, &b, CAR, &slow(20_000), true).unwrap();
    assert_eq!(small.delay_ms, 20_000);
    let big = route(&ix, &a, &b, CAR, &slow(600_000), true).unwrap();
    assert_eq!(big.delay_ms, 0);
    let stubborn = route(&ix, &a, &b, CAR, &slow(600_000), false).unwrap();
    assert_eq!(stubborn.delay_ms, 600_000);
}

#[test]
fn dead_end_oneway_is_not_snapped_to() {
    // Node 4 can be entered by car but never left, so cars must not be sent there.
    let pts = [Pt::new(51.10, 71.40), Pt::new(51.11, 71.40), Pt::new(51.12, 71.40)];
    let road = |a, b, back| Road { way: a as i64 * 10 + b as i64, nodes: vec![a, b], name: 0, fwd: TWO, back, kmh: 36 };
    let g = graph(&[road(0, 1, TWO), road(1, 2, FOOT)], &pts, |_| false, |_| false, &[]);
    let cars = g.edges.iter().filter(|e| e.flags & CAR != 0).count();
    let feet = g.edges.iter().filter(|e| e.flags & FOOT != 0).count();
    assert_eq!((cars, feet), (2, 4));
}

#[test]
fn broken_files_are_refused() {
    let path = std::env::temp_dir().join(format!("map2log-{}-bad.idx", std::process::id()));
    std::fs::write(&path, b"MAP2LOG1 but cut short").unwrap();
    assert!(Index::open(&path).is_err());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn votes_survive_a_replay() {
    use crate::reports::{Reports, now};
    let ix = square(TWO, TWO, "votes");
    let path = std::env::temp_dir().join(format!("map2log-{}-votes.jsonl", std::process::id()));
    let t = now();
    let add = |id: &str| {
        format!(
            r#"{{"op":"add","id":"{id}","at":{},"kind":"jam","lat":51.1,"lon":71.405,"expires_at":{}}}"#,
            t - 2400,
            t - 600
        )
    };
    let vote = |id: &str, at: u64| format!(r#"{{"op":"vote","id":"{id}","at":{at},"still_there":true}}"#);
    // "kept" was confirmed while active; "late" only after it had expired.
    let log = [add("kept"), add("late"), vote("kept", t - 1200), vote("late", t - 60), vote("kept", u64::MAX)];
    std::fs::write(&path, log.join("\n") + "\n").unwrap();
    let mut r = Reports::new(path.clone());
    r.sync(&ix).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(r.active.keys().collect::<Vec<_>>(), ["kept"]);
    assert!(!r.effects.is_empty());
}

/// Ways are numbered by their end nodes: 1 is west (0-1), 12 north, 23 east, 3 south (0-3).
fn turn(kind: &str, from: i64, via: u32, to: i64) -> Turn {
    Turn { kind: kind.into(), from: vec![from], via: Via::Point(via), to: vec![to] }
}

#[test]
fn banned_turn_forces_the_long_way() {
    // Heading south on the west side, the left turn onto the south side is banned.
    let (from, to) = ((51.101, 71.3999), (51.0999, 71.405));
    let fx = Effects::new();
    let free = metres(&square(TWO, TWO, "free"), from, to, CAR, &fx).unwrap();
    assert!((free - 461.0).abs() < 5.0, "{free}");
    for (kind, to_way) in [("no_left_turn", 3), ("only_left_turn", 3)] {
        let ix = square_with(TWO, TWO, kind, &[turn(kind, 1, 0, to_way)]);
        let car = metres(&ix, from, to, CAR, &fx).unwrap();
        let walk = metres(&ix, from, to, FOOT, &fx).unwrap();
        let back = metres(&ix, to, from, CAR, &fx).unwrap();
        assert_eq!(car > 2000.0, kind == "no_left_turn", "{kind} {car}");
        assert!((walk - free).abs() < 1.0 && (back - free).abs() < 1.0);
    }
}

#[test]
fn only_restriction_bans_the_other_roads() {
    // A crossroads: from the south (0-4) you may only go straight on to the north (4-1).
    let c = Pt::new(51.10, 71.40);
    let pts = [Pt::new(51.09, 71.40), Pt::new(51.11, 71.40), Pt::new(51.10, 71.39), Pt::new(51.10, 71.41), c];
    let road = |a: u32| Road { way: a as i64, nodes: vec![a, 4], name: 0, fwd: TWO, back: TWO, kmh: 36 };
    let g = graph(&[road(0), road(1), road(2), road(3)], &pts, |_| false, |_| false, &[turn("only_straight_on", 0, 4, 1)]);
    // Banned from the south: west and east. Turning back follows the dead-end rule.
    assert_eq!(g.bans.len(), 2);
    assert!(g.bans.iter().all(|b| b[0] == g.bans[0][0]));
    let allowed = g.edges.iter().position(|e| g.nodes[e.to as usize] == pts[1]).unwrap() as u32;
    assert!(g.bans.iter().all(|b| b[1] != allowed));
}

#[test]
fn only_u_turn_keeps_the_road_usable() {
    let ix = square_with(TWO, TWO, "only-u", &[turn("only_u_turn", 1, 0, 1)]);
    let fx = Effects::new();
    // South on the west side, you must turn back at the corner, so reach the south side the long way.
    assert!(metres(&ix, (51.101, 71.3999), (51.0999, 71.405), CAR, &fx).unwrap() > 2000.0);
    // Of 10 directed pieces, 3 (0-3, 3-2, 2-1) can only be entered through the banned turn.
    assert_eq!(ix.edges().iter().filter(|e| e.flags & CAR != 0).count(), 7);
}

#[test]
fn closed_mandatory_road_allows_turning_back_unless_signed() {
    // At the south-west corner only the left turn is allowed, and that road is closed.
    let (from, to) = ((51.1055, 71.3999), (51.1064, 71.405));
    for (signs, works) in [(vec![], true), (vec![turn("no_u_turn", 1, 0, 1)], false)] {
        let mut turns = signs;
        turns.push(turn("only_left_turn", 1, 0, 3));
        let ix = square_with(TWO, TWO, &format!("closed-{works}"), &turns);
        let south = snap(&ix, Pt::new(51.10, 71.405), CAR, 100.0, &Effects::new()).unwrap();
        let fx: Effects = south.on.iter().map(|e| (e.0, Effect { closed: true, ..Default::default() })).collect();
        // Start on the piece heading south only.
        let mut a = snap(&ix, Pt::new(from.0, from.1), CAR, 100.0, &fx).unwrap();
        a.on.retain(|e| ix.nodes()[ix.edges()[e.0 as usize].to as usize] == Pt::new(51.10, 71.40));
        let b = snap(&ix, Pt::new(to.0, to.1), CAR, 100.0, &fx).unwrap();
        assert_eq!(route(&ix, &a, &b, CAR, &fx, true).is_some(), works);
    }
}

#[test]
fn ban_through_a_middle_road() {
    // West side, then the south side, then up the east side is banned as one movement.
    let t = Turn { kind: "no_u_turn".into(), from: vec![1], via: Via::Way(3), to: vec![23] };
    let (ix, free) = (square_with(TWO, TWO, "long", &[t]), square(TWO, TWO, "long-free"));
    let fx = Effects::new();
    let go = |ix: &Index, a, b| metres(ix, a, b, CAR, &fx).unwrap();
    let (west, south, east) = ((51.101, 71.3999), (51.0999, 71.405), (51.101, 71.4101));
    assert!(go(&ix, west, east) > go(&free, west, east) + 500.0);
    // Each half is still fine.
    assert_eq!(go(&ix, west, south), go(&free, west, south));
    assert_eq!(go(&ix, south, east), go(&free, south, east));
    assert_eq!(go(&ix, east, west), go(&free, east, west));
}

/// Compares the real search with a plain Dijkstra on an imported city. The plain one has no
/// estimate and no shortcuts: a label is the last two pieces, which is all any ban looks at.
///   MAP2LOG_INDEX=data/astana.idx cargo test --profile fast dijkstra -- --ignored --nocapture
#[test]
#[ignore = "needs an imported city"]
fn dijkstra_agrees() {
    use crate::route::{LOCAL_MS, choice_ms, delay_ms, free_ms};
    use std::{cmp::Reverse, collections::BinaryHeap};
    let ix = Index::open(std::path::Path::new(&std::env::var("MAP2LOG_INDEX").unwrap())).unwrap();
    let trips: u64 = std::env::var("MAP2LOG_TRIPS").map_or(200, |n| n.parse().unwrap());
    let edges = ix.edges();

    let plain = |a: &[(u32, f64)], b: &[(u32, f64)], mode: u8, fx: &Effects, avoid: bool| -> Option<u32> {
        let cost = |i: u32| {
            let free = choice_ms(&edges[i as usize], mode);
            match fx.get(&i).filter(|_| avoid && mode == CAR) {
                Some(f) if f.closed => None,
                Some(f) => Some(free + delay_ms(&edges[i as usize], f)),
                None => Some(free),
            }
        };
        let part = |i, share: f64| cost(i).map(|c| (c as f64 * share) as u32);
        let mut best = u32::MAX;
        let mut done: HashMap<(u32, u32), u32> = HashMap::new();
        let mut heap = BinaryHeap::new();
        for &(i, t) in a {
            for &(_, u) in b.iter().filter(|e| e.0 == i && e.1 >= t) {
                best = best.min(part(i, u - t).unwrap_or(u32::MAX));
            }
            heap.extend(part(i, 1.0 - t).map(|c| Reverse((c, u32::MAX, i))));
        }
        while let Some(Reverse((c, before, at))) = heap.pop() {
            if c >= best {
                break;
            }
            if done.insert((before, at), c).is_some_and(|old| { done.insert((before, at), old); true }) {
                continue;
            }
            let here = &edges[at as usize];
            let all: Vec<u32> = ix.out(here.to).map(|i| i as u32).filter(|&i| edges[i as usize].flags & mode != 0).collect();
            let legal = |i: u32| {
                mode != CAR || !ix.bans().binary_search(&[at, i]).is_ok() && !ix.long_bans().binary_search(&[before, at, i]).is_ok()
            };
            let back = |i: u32| Some(i) == ix.twin(at);
            let onward: Vec<u32> = all.iter().copied().filter(|&i| !back(i) && legal(i) && cost(i).is_some()).collect();
            let next = if onward.is_empty() { all.into_iter().filter(|&i| legal(i)).collect() } else { onward };
            for i in next {
                let local = |e: &Edge| mode == CAR && e.flags & LOCAL != 0;
                let c = c + if local(&edges[i as usize]) && !local(here) { LOCAL_MS } else { 0 };
                for &(_, t) in b.iter().filter(|e| e.0 == i) {
                    best = best.min(part(i, t).map_or(u32::MAX, |p| c + p));
                }
                // Only a middle piece needs to remember how it was reached.
                let first = ix.long_bans().partition_point(|b| b[..2] < [at, i][..]);
                let known = ix.long_bans().get(first).is_some_and(|b| b[..2] == [at, i]);
                heap.extend(cost(i).map(|w| Reverse((c + w, if known { at } else { u32::MAX }, i))));
            }
        }
        (best != u32::MAX).then_some(best)
    };

    let check = |seed: u64| -> (u32, u32, u32) {
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut rnd = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as usize % n
        };
        let mode = [CAR, CAR, CAR, BIKE, FOOT][seed as usize % 5];
        let avoid = seed % 7 != 0;
        let mut fx = Effects::new();
        if seed % 2 == 0 {
            // Reports all over the city: closures, jams and delays.
            for k in 0..edges.len() / 50 {
                let f = match k % 3 {
                    0 => Effect { closed: true, ..Default::default() },
                    1 => Effect { jam_kmh: Some(5), ..Default::default() },
                    _ => Effect { add_ms: 120_000, ..Default::default() },
                };
                fx.insert(rnd(edges.len()) as u32, f);
            }
        }
        let mut end = || {
            let p = ix.nodes()[rnd(ix.nodes().len())];
            // Walks and rides stay in one part of town.
            snap(&ix, p, mode, 2000.0, &fx)
        };
        let (Some(a), Some(b)) = (end(), end()) else { return (0, 0, 0) };
        if mode != CAR && a.at.dist(b.at) > 12_000.0 {
            return (0, 0, 0);
        }
        let want = plain(&a.on, &b.on, mode, &fx, avoid);
        let got = route(&ix, &a, &b, mode, &fx, avoid);
        let Some(p) = &got else {
            assert_eq!(want, None, "trip {seed}: Dijkstra found a way");
            return (1, 0, 1);
        };
        // The route must be connected and legal, and cost what Dijkstra says is the least.
        let mut local = 0;
        for (n, w) in p.legs.windows(2).enumerate() {
            let (i, j) = (w[0].edge, w[1].edge);
            assert_eq!(edges[i as usize].to, ix.edge_from(j), "trip {seed}: the route jumps");
            assert!(edges[j as usize].flags & mode != 0, "trip {seed}: not allowed for this mode");
            assert!(!(avoid && mode == CAR && fx.get(&j).is_some_and(|f| f.closed)), "trip {seed}: closed road");
            if mode == CAR {
                assert!(ix.bans().binary_search(&[i, j]).is_err(), "trip {seed}: banned turn");
                if n > 0 {
                    assert!(ix.long_bans().binary_search(&[p.legs[n - 1].edge, i, j]).is_err(), "trip {seed}: long ban");
                }
                local += (edges[j as usize].flags & LOCAL != 0 && edges[i as usize].flags & LOCAL == 0) as u32;
            }
        }
        let extra = |l: &crate::route::Leg| {
            let e = &edges[l.edge as usize];
            (choice_ms(e, mode) - free_ms(e, mode)) as f64 * (l.to - l.from)
        };
        let longer = p.legs.iter().map(extra).sum::<f64>() as i64;
        let cost = longer + p.ms as i64 - if avoid { 0 } else { p.delay_ms as i64 } + (local * LOCAL_MS) as i64;
        let want = want.expect("Dijkstra found no way") as i64;
        assert!((cost - want).abs() <= 5, "trip {seed}, mode {mode}: {cost} ms, Dijkstra {want} ms");
        (1, (mode == CAR) as u32, 0)
    };
    let next = std::sync::atomic::AtomicU64::new(1);
    let work = || {
        let mut sum = (0, 0, 0);
        loop {
            let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if seed > trips {
                return sum;
            }
            let r = check(seed);
            sum = (sum.0 + r.0, sum.1 + r.1, sum.2 + r.2);
        }
    };
    let sums: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = (0..6).map(|_| s.spawn(work)).collect();
        all.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let sum = sums.iter().fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2));
    println!("{} trips agree with Dijkstra, {} by car, {} with no way through for either", sum.0, sum.1, sum.2);
    assert!(sum.0 as u64 > trips / 2);
}
