//! Turns an OpenStreetMap .osm.pbf extract into the index for one city.
use crate::index::*;
use crate::route::landmarks;
use crate::search::{self, tokens};
use osmpbf::{Element, ElementReader, RelMemberType};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

type Tags = HashMap<String, String>;
type Error = Box<dyn std::error::Error>;

struct Way {
    id: i64,
    tags: Tags,
    refs: Vec<i64>,
}

/// Runs `f` over every element in parallel and joins the results.
fn scan<T: Send>(pbf: &Path, f: impl Fn(Element) -> Option<T> + Sync + Send) -> Result<Vec<T>, Error> {
    Ok(ElementReader::from_path(pbf)?.par_map_reduce(
        |e| f(e).into_iter().collect(),
        Vec::new,
        |mut a: Vec<T>, mut b| {
            if a.len() < b.len() {
                std::mem::swap(&mut a, &mut b);
            }
            a.append(&mut b);
            a
        },
    )?)
}

/// Copies the tags, minus the many that nothing here reads. On a big city that saves gigabytes.
fn own<'a>(tags: impl Iterator<Item = (&'a str, &'a str)>) -> Tags {
    const UNUSED: [&str; 14] = [
        "building:", "roof:", "source", "nycdoitt:", "height", "ele", "created_by", "ref:", "start_date", "tiger:",
        "note", "fixme", "canvec:", "KSJ2:",
    ];
    tags.filter(|(k, _)| !UNUSED.iter().any(|u| k.starts_with(u))).map(|(k, v)| (k.into(), v.into())).collect()
}

fn get<'a>(t: &'a Tags, k: &str) -> &'a str {
    t.get(k).map_or("", |s| s.as_str())
}

fn first<'a>(t: &'a Tags, keys: &[&str]) -> &'a str {
    keys.iter().map(|k| get(t, k)).find(|v| !v.is_empty()).unwrap_or("")
}

fn node_parts(e: &Element) -> Option<(i64, Pt)> {
    match e {
        Element::Node(n) => Some((n.id(), Pt { lat: n.decimicro_lat(), lon: n.decimicro_lon() })),
        Element::DenseNode(n) => Some((n.id(), Pt { lat: n.decimicro_lat(), lon: n.decimicro_lon() })),
        _ => None,
    }
}

fn node_tags(e: &Element) -> Tags {
    match e {
        Element::Node(n) => own(n.tags()),
        Element::DenseNode(n) => own(n.tags()),
        _ => Tags::new(),
    }
}

/// The place category, or None if this object is not something people look for.
fn category(t: &Tags) -> Option<String> {
    const KEYS: [&str; 13] = [
        "amenity", "shop", "tourism", "healthcare", "office", "leisure", "craft", "historic", "aeroway",
        "railway", "public_transport", "highway", "place",
    ];
    /// Worth listing even without a name.
    const UNNAMED: [&str; 14] = [
        "atm", "pharmacy", "toilets", "fuel", "parking", "drinking_water", "hospital", "clinic", "police",
        "charging_station", "car_wash", "supermarket", "convenience", "post_box",
    ];
    let named = !first(t, &["name", "name:ru", "name:kk", "name:en", "brand", "operator"]).is_empty();
    for k in KEYS {
        let v = get(t, k);
        let ok = match k {
            _ if v.is_empty() || v == "no" => false,
            "highway" => v == "bus_stop",
            "railway" | "public_transport" => v == "station",
            "aeroway" => matches!(v, "aerodrome" | "terminal"),
            _ => true,
        };
        if ok && (named || UNNAMED.contains(&v)) {
            return Some(if v == "yes" { k.into() } else { v.into() });
        }
    }
    match get(t, "building") {
        "" | "no" => None,
        _ if get(t, "name").is_empty() => None,
        "yes" => Some("building".into()),
        v => Some(v.into()),
    }
}

fn address(t: &Tags) -> String {
    let street = first(t, &["addr:street", "addr:place"]);
    let number = get(t, "addr:housenumber");
    if street.is_empty() || number.is_empty() { String::new() } else { format!("{street}, {number}") }
}

/// Which modes may use this way, as (forward flags, backward flags, car km/h).
fn access(t: &Tags) -> Option<(u8, u8, u8)> {
    let hw = get(t, "highway");
    // Typical city driving speeds, not limits. Estimates only: OSM has no measured speeds.
    let (mut modes, base) = match hw.strip_suffix("_link").unwrap_or(hw) {
        "motorway" => (CAR, 90),
        "trunk" => (MODES, 60),
        "primary" => (MODES, 42),
        "secondary" => (MODES, 38),
        "tertiary" => (MODES, 34),
        "unclassified" => (MODES, 30),
        "residential" | "road" => (MODES, 25),
        "service" => (MODES, 14),
        "living_street" => (MODES, 12),
        "cycleway" | "path" | "track" => (BIKE | FOOT, 12),
        "footway" | "pedestrian" | "steps" => (FOOT, 12),
        _ => return None,
    };
    let barred = |v: &str| matches!(v, "no" | "private" | "agricultural" | "forestry" | "delivery" | "use_sidepath");
    let open = |v: &str| matches!(v, "yes" | "designated" | "permissive" | "destination");
    for (bit, keys) in [
        (CAR, &["motorcar", "motor_vehicle", "vehicle", "access"][..]),
        (BIKE, &["bicycle", "vehicle", "access"]),
        (FOOT, &["foot", "access"]),
    ] {
        let v = first(t, keys);
        if barred(v) {
            modes &= !bit;
        } else if open(v) && !get(t, keys[0]).is_empty() && hw != "steps" {
            modes |= bit;
        }
    }
    // "customers" and the like: fine to arrive or leave by, not to pass through.
    let local = matches!(
        first(t, &["motorcar", "motor_vehicle", "vehicle", "access"]),
        "destination" | "customers" | "permit" | "residents"
    );
    let speed = get(t, "maxspeed");
    let limit = match speed.strip_suffix("mph") {
        Some(mph) => mph.trim().parse::<f64>().ok().map(|v| v * 1.609),
        None => speed.trim_end_matches("km/h").trim().parse().ok(),
    };
    let kmh = match limit {
        Some(l) if base > 14 => (l * 0.7).clamp(5.0, 110.0) as u8,
        _ => base,
    };
    let ring = matches!(get(t, "junction"), "roundabout" | "circular");
    let one = get(t, "oneway");
    let (mut fwd, mut back) = (modes, modes);
    if one == "-1" || one == "reverse" {
        fwd &= FOOT;
    } else if matches!(one, "yes" | "1" | "true") || (one != "no" && (ring || hw == "motorway")) {
        back &= FOOT;
    }
    if matches!(get(t, "oneway:bicycle"), "no") {
        fwd |= modes & BIKE;
        back |= modes & BIKE;
    }
    let extra = if ring { ROUNDABOUT } else { 0 } | if hw == "steps" { STEPS } else { 0 } | if local { LOCAL } else { 0 };
    (modes != 0).then_some((fwd | extra, back | extra, kmh))
}

#[derive(Default)]
struct Strings {
    bytes: Vec<u8>,
    seen: HashMap<String, u32>,
}

impl Strings {
    fn add(&mut self, s: &str) -> u32 {
        if let Some(&at) = self.seen.get(s) {
            return at;
        }
        let at = self.bytes.len() as u32;
        self.bytes.extend((s.len() as u32).to_le_bytes());
        self.bytes.extend(s.as_bytes());
        self.seen.insert(s.into(), at);
        at
    }
}

struct RawPlace<'a> {
    osm: u64,
    at: Pt,
    tags: &'a Tags,
}

type Rel = (i64, Tags, Vec<i64>);

fn is_boundary(t: &Tags, area: &str) -> bool {
    get(t, "boundary") == "administrative"
        && ["name", "name:en", "name:ru", "name:kk"].iter().any(|k| get(t, k).eq_ignore_ascii_case(area))
}

fn boundary_box(pbf: &Path, area: &str, rels: &[Rel]) -> Result<(i32, i32, i32, i32), Error> {
    let city = rels
        .iter()
        .filter(|r| is_boundary(&r.1, area))
        .min_by_key(|r| get(&r.1, "admin_level").parse::<u32>().unwrap_or(99))
        .ok_or(format!("no administrative boundary named {area} in this extract; give --bbox west,south,east,north"))?;
    let members: HashSet<i64> = city.2.iter().copied().collect();
    let refs: HashSet<i64> = scan(pbf, |e| match e {
        Element::Way(w) if members.contains(&w.id()) => Some(w.refs().collect::<Vec<_>>()),
        _ => None,
    })?
    .into_iter()
    .flatten()
    .collect();
    let edge = scan(pbf, |e| node_parts(&e).filter(|(id, _)| refs.contains(id)).map(|n| n.1))?;
    let min = |f: fn(&Pt) -> i32| edge.iter().map(f).min();
    let max = |f: fn(&Pt) -> i32| edge.iter().map(f).max();
    let (Some(s), Some(w), Some(n), Some(e)) = (min(|p| p.lat), min(|p| p.lon), max(|p| p.lat), max(|p| p.lon))
    else {
        return Err("the boundary has no points in this extract".into());
    };
    const PAD: i32 = 300_000; // 0.03 degrees
    Ok((w - PAD, s - PAD, e + PAD, n + PAD))
}

pub fn run(pbf: &Path, area: &str, bbox: Option<[f64; 4]>, out: &Path) -> Result<(), Error> {
    // 1. Relations: the city boundary, plus places mapped as multipolygons.
    let mut rels: Vec<Rel> = scan(pbf, |e| {
        let Element::Relation(r) = e else { return None };
        let tags = own(r.tags());
        let boundary = is_boundary(&tags, area);
        if !boundary && category(&tags).is_none() && address(&tags).is_empty() {
            return None;
        }
        let ways = r
            .members()
            .filter(|m| m.member_type == RelMemberType::Way && m.role().is_ok_and(|r| r != "inner"))
            .map(|m| m.member_id)
            .collect();
        Some((r.id(), tags, ways))
    })?;
    rels.sort_unstable_by_key(|r| r.0); // the same extract always gives the same file
    // 2. The box to cover: as given, or around the boundary with a margin for ring roads.
    let (west, south, east, north) = match bbox {
        Some([w, s, e, n]) => (Pt::new(s, w).lon, Pt::new(s, w).lat, Pt::new(n, e).lon, Pt::new(n, e).lat),
        None => boundary_box(pbf, area, &rels)?,
    };
    let (cell_lat, mid) = (20_000, ((south as f64 + north as f64) / 2e7).to_radians());
    let cell_lon = (cell_lat as f64 / mid.cos()) as i32;
    let mut meta = Meta {
        west,
        south,
        east,
        north,
        cell_lat,
        cell_lon,
        cols: ((east - west) / cell_lon + 1) as u32,
        rows: ((north - south) / cell_lat + 1) as u32,
        area: 0,
        max_kmh: 0,
    };
    eprintln!("{area}: {:.3},{:.3} to {:.3},{:.3}", west as f64 / 1e7, south as f64 / 1e7, east as f64 / 1e7, north as f64 / 1e7);

    // 3. Ways that touch the box and carry something useful.
    let mut inside: Vec<i64> = scan(pbf, |e| node_parts(&e).filter(|n| meta.contains(n.1)).map(|n| n.0))?;
    inside.sort_unstable();
    let rel_ways: HashSet<i64> = rels.iter().flat_map(|r| r.2.iter().copied()).collect();
    let mut ways: Vec<Way> = scan(pbf, |e| {
        let Element::Way(w) = e else { return None };
        let refs: Vec<i64> = w.refs().collect();
        if !refs.iter().any(|r| inside.binary_search(r).is_ok()) {
            return None;
        }
        let tags = own(w.tags());
        let use_it = rel_ways.contains(&w.id())
            || tags.contains_key("highway")
            || category(&tags).is_some()
            || !address(&tags).is_empty();
        use_it.then(|| Way { id: w.id(), tags, refs })
    })?;
    ways.sort_unstable_by_key(|w| w.id);
    drop(inside);

    // 4. Points in the box that those ways use, or that carry tags themselves. Most points are
    // corners of buildings nobody can search for, and would fill gigabytes.
    let mut used: Vec<i64> = ways.iter().flat_map(|w| w.refs.iter().copied()).collect();
    used.sort_unstable();
    used.dedup();
    struct Seen {
        id: i64,
        at: Pt,
        /// Most of the millions of nodes only shape a line and have no tags.
        tags: Option<Box<Tags>>,
    }
    let mut seen: Vec<Seen> = scan(pbf, |e| {
        let (id, at) = node_parts(&e)?;
        if !meta.contains(at) {
            return None;
        }
        let tags = Some(node_tags(&e)).filter(|t| !t.is_empty()).map(Box::new);
        (tags.is_some() || used.binary_search(&id).is_ok()).then_some(Seen { id, at, tags })
    })?;
    seen.sort_unstable_by_key(|n| n.id);
    let find = |id: i64| seen.binary_search_by_key(&id, |n| n.id).ok();
    drop(used);

    let centre = |ids: &mut dyn Iterator<Item = i64>| {
        let p: Vec<Pt> = ids.filter_map(|r| find(r).map(|i| seen[i].at)).collect();
        let mid = |f: fn(&Pt) -> i32| Some(((p.iter().map(f).min()? as i64 + p.iter().map(f).max()? as i64) / 2) as i32);
        Some(Pt { lat: mid(|p| p.lat)?, lon: mid(|p| p.lon)? })
    };

    let mut raw: Vec<RawPlace> = Vec::new();
    for n in &seen {
        if let Some(tags) = n.tags.as_deref().filter(|t| category(t).is_some() || !address(t).is_empty()) {
            raw.push(RawPlace { osm: (n.id as u64) << 2, at: n.at, tags });
        }
    }
    for w in &ways {
        if (category(&w.tags).is_some() || !address(&w.tags).is_empty())
            && let Some(at) = centre(&mut w.refs.iter().copied())
        {
            raw.push(RawPlace { osm: (w.id as u64) << 2 | 1, at, tags: &w.tags });
        }
    }
    for (id, tags, members) in &rels {
        let mut ids = members
            .iter()
            .filter_map(|m| ways.binary_search_by_key(m, |w| w.id).ok())
            .flat_map(|i| ways[i].refs.iter().copied());
        if get(tags, "boundary") != "administrative"
            && let Some(at) = centre(&mut ids)
        {
            raw.push(RawPlace { osm: (*id as u64) << 2 | 2, at, tags });
        }
    }

    // Named streets are searchable too. The longest piece stands for the street, and its
    // translations let people find an address in any language.
    let mut streets: BTreeMap<&str, (usize, &Way, HashSet<&str>)> = BTreeMap::new();
    for w in ways.iter().filter(|w| access(&w.tags).is_some() && !get(&w.tags, "name").is_empty()) {
        let s = streets.entry(get(&w.tags, "name")).or_insert((0, w, HashSet::new()));
        if w.refs.len() > s.0 {
            (s.0, s.1) = (w.refs.len(), w);
        }
        s.2.extend(["name:ru", "name:kk", "name:en", "old_name", "alt_name"].iter().map(|k| get(&w.tags, k)));
    }

    let mut strings = Strings::default();
    strings.add("");
    meta.area = strings.add(area);
    struct Draft {
        place: Place,
        /// (number of the word, field)
        words: Vec<(u32, u32)>,
    }
    let mut vocab: HashMap<String, u32> = HashMap::new();
    let mut drafts: Vec<Draft> = Vec::new();
    let mut push = |osm: u64, at: Pt, t: &Tags, name: &str, cat: &str, address: &str| {
        let mut words = Vec::new();
        for k in ["name", "name:ru", "name:kk", "name:en", "alt_name", "old_name", "short_name", "official_name", "brand", "iata"] {
            words.extend(tokens(get(t, k)).into_iter().map(|w| (w, search::IN_NAME)));
        }
        // Mapped as 東京, but everybody types 東京駅.
        if cat == "station" && name.chars().all(search::is_cjk) && !name.ends_with('駅') {
            words.extend(tokens(&format!("{name}駅")).into_iter().map(|w| (w, search::IN_NAME)));
        }
        words.extend(tokens(cat).into_iter().map(|w| (w, search::IN_CATEGORY)));
        words.extend(tokens(search::category_words(cat)).into_iter().map(|w| (w, search::IN_CATEGORY)));
        words.extend(tokens(address).into_iter().map(|w| (w, search::IN_ADDRESS)));
        let street = first(t, &["addr:street", "addr:place"]);
        if let Some(s) = streets.get(street).filter(|_| !address.is_empty()) {
            words.extend(s.2.iter().flat_map(|n| tokens(n)).map(|w| (w, search::IN_ADDRESS)));
        }
        let mut number = |w| {
            let next = vocab.len() as u32;
            *vocab.entry(w).or_insert(next)
        };
        let words = words.into_iter().map(|(w, field)| (number(w), field)).collect();
        // Famous places have their name translated into many languages.
        let fame = t.keys().filter(|k| k.starts_with("name:")).count() as u32 / 4;
        let known = ["wikidata", "wikipedia"].iter().any(|k| !get(t, k).is_empty()) as u32 + fame.min(4);
        let web = match first(t, &["website", "contact:website"]) {
            w if w.is_empty() || w.contains("://") => w.to_string(),
            w => format!("https://{w}"),
        };
        drafts.push(Draft {
            place: Place {
                osm,
                lat: at.lat,
                lon: at.lon,
                name: strings.add(name),
                name_en: strings.add(get(t, "name:en")),
                name_ru: strings.add(get(t, "name:ru")),
                name_kk: strings.add(get(t, "name:kk")),
                category: strings.add(cat),
                address: strings.add(address),
                phone: strings.add(first(t, &["phone", "contact:phone", "contact:mobile"])),
                hours: strings.add(get(t, "opening_hours")),
                website: strings.add(&web),
                rank: known + !matches!(cat, "address" | "building" | "street" | "bus_stop") as u32
                    // An airport with airline flights beats the stations and car parks named after it.
                    + !get(t, "iata").is_empty() as u32,
            },
            words,
        });
    };
    for r in &raw {
        if !meta.contains(r.at) {
            continue;
        }
        let addr = address(r.tags);
        let cat = category(r.tags).unwrap_or("address".into());
        let label = cat.replace('_', " ");
        let name = match first(r.tags, &["name", "name:ru", "name:kk", "name:en", "brand", "operator"]) {
            "" if cat == "address" => &addr,
            "" => &label,
            n => n,
        };
        push(r.osm, r.at, r.tags, name, &cat, &addr);
    }
    for (name, (_, way, _)) in &streets {
        let mid = way.refs[way.refs.len() / 2];
        let at = find(mid).map(|i| seen[i].at).or_else(|| centre(&mut way.refs.iter().copied()));
        push((way.id as u64) << 2 | 1, at.unwrap(), &way.tags, name, "street", "");
    }

    // Sorting by grid cell makes "what is near here" a few contiguous reads.
    drafts.sort_by_key(|d| (meta.cell_id(search::pt(&d.place)), d.place.osm));
    let cells = (meta.cols * meta.rows) as usize;
    let place_cells = offsets(cells, drafts.iter().map(|d| meta.cell_id(search::pt(&d.place))));
    let mut found: Vec<Vec<u32>> = vec![Vec::new(); vocab.len()];
    for (i, d) in drafts.iter().enumerate() {
        for &(w, field) in &d.words {
            found[w as usize].push((i as u32) << 2 | field);
        }
    }
    let (mut toks, mut posts) = (Vec::new(), Vec::new());
    for (w, n) in vocab.into_iter().collect::<BTreeMap<_, _>>() {
        let mut p = std::mem::take(&mut found[n as usize]);
        p.sort_unstable();
        p.dedup();
        toks.push(Token { text: strings.add(&w), posts: posts.len() as u32 });
        posts.extend(p);
    }
    toks.push(Token { text: 0, posts: posts.len() as u32 });
    let places: Vec<Place> = drafts.iter().map(|d| d.place).collect();

    // Roads: cut each way wherever it meets another one.
    let mut roads: Vec<Road> = Vec::new();
    for w in &ways {
        let Some((fwd, back, kmh)) = access(&w.tags) else { continue };
        let name = strings.add(first(&w.tags, &["name", "ref"]));
        // A way that leaves the box continues as separate runs.
        let ids: Vec<Option<usize>> = w.refs.iter().map(|&r| find(r)).collect();
        for run in ids.split(|i| i.is_none()).filter(|r| r.len() > 1) {
            roads.push(Road { way: w.id, nodes: run.iter().map(|i| i.unwrap() as u32).collect(), name, fwd, back, kmh });
        }
    }
    let points: Vec<Pt> = seen.iter().map(|n| n.at).collect();
    let signal = |i: u32| seen[i as usize].tags.as_ref().is_some_and(|t| get(t, "highway") == "traffic_signals");
    let blocked = |i: u32| {
        let Some(t) = &seen[i as usize].tags else { return false };
        let barrier = get(t, "barrier");
        match first(t, &["motorcar", "motor_vehicle", "vehicle", "access"]) {
            _ if barrier.is_empty() => false,
            "no" | "private" => true,
            "yes" | "permissive" | "designated" | "destination" | "customers" => false,
            // Things built to let cars through; bollards, planters, blocks and the rest are not.
            _ => !matches!(
                barrier,
                "gate" | "lift_gate" | "swing_gate" | "sliding_gate" | "toll_booth" | "border_control" | "cattle_grid"
                    | "sally_port" | "entrance" | "height_restrictor" | "arch" | "kerb" | "no" | "yes"
            ),
        }
    };
    // Turn restrictions that apply to cars all the time.
    let turns: Vec<Turn> = scan(pbf, |e| {
        let Element::Relation(r) = e else { return None };
        let t = own(r.tags());
        let kind = first(&t, &["restriction:motorcar", "restriction:motor_vehicle", "restriction"]);
        if get(&t, "type") != "restriction"
            || kind.is_empty()
            || get(&t, "except").split(';').any(|v| matches!(v.trim(), "motorcar" | "motor_vehicle"))
        {
            return None;
        }
        let ids = |role: &str, kind: RelMemberType| -> Vec<i64> {
            let same = |m: &osmpbf::RelMember| m.member_type == kind && m.role().is_ok_and(|r| r == role);
            r.members().filter(same).map(|m| m.member_id).collect()
        };
        let via = match (&ids("via", RelMemberType::Node)[..], &ids("via", RelMemberType::Way)[..]) {
            (&[n], []) => Via::Point(find(n)? as u32),
            ([], &[w]) => Via::Way(w),
            _ => return None,
        };
        let (from, to) = (ids("from", RelMemberType::Way), ids("to", RelMemberType::Way));
        Some(Turn { kind: kind.into(), from, via, to })
    })?;
    let g = graph(&roads, &points, signal, blocked, &turns);
    meta.max_kmh = g.edges.iter().map(|e| e.kmh as u32).max().unwrap_or(1);

    let mut cell_items: Vec<(u32, u32)> = Vec::new();
    for from in 0..g.nodes.len() {
        for i in g.first_out[from]..g.first_out[from + 1] {
            let e = &g.edges[i as usize];
            // One direction is enough when the other exists; `twin` finds it.
            if e.flags & REVERSED != 0 && e.flags & ROUNDABOUT == 0 && has_twin(&g, from as u32, i) {
                continue;
            }
            let mut line = vec![g.nodes[from]];
            let mid = &g.geom[e.geom as usize..][..e.geom_n as usize];
            if e.flags & REVERSED != 0 { line.extend(mid.iter().rev()) } else { line.extend(mid) }
            line.push(g.nodes[e.to as usize]);
            for s in line.windows(2) {
                let ((ax, ay), (bx, by)) = (meta.cell(s[0]), meta.cell(s[1]));
                for y in ay.min(by)..=ay.max(by) {
                    for x in ax.min(bx)..=ax.max(bx) {
                        cell_items.push((y * meta.cols + x, i));
                    }
                }
            }
        }
    }
    cell_items.sort_unstable();
    cell_items.dedup();

    let landmarks = landmarks(g.nodes.len(), &g.first_out, &g.edges);
    let b = Build {
        meta,
        strings: strings.bytes,
        places,
        place_cells,
        tokens: toks,
        posts,
        nodes: g.nodes,
        first_out: g.first_out,
        edges: g.edges,
        geom: g.geom,
        edge_cells: offsets(cells, cell_items.iter().map(|c| c.0)),
        cell_edges: cell_items.iter().map(|c| c.1).collect(),
        bans: g.bans,
        long_bans: g.long_bans,
        landmarks,
    };
    b.write(out)?;
    eprintln!(
        "{} places, {} words, {} junctions, {} road pieces, {} banned turns, {:.1} MB -> {}",
        b.places.len(),
        b.tokens.len() - 1,
        b.nodes.len(),
        b.edges.len(),
        b.bans.len() + b.long_bans.len(),
        std::fs::metadata(out)?.len() as f64 / 1e6,
        out.display()
    );
    Ok(())
}

/// Start offsets per bucket for items already sorted by bucket.
fn offsets(buckets: usize, sorted: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut v = vec![0u32; buckets + 1];
    for b in sorted {
        v[b as usize + 1] += 1;
    }
    for i in 0..buckets {
        v[i + 1] += v[i];
    }
    v
}

pub struct Road {
    pub way: i64,
    pub nodes: Vec<u32>,
    pub name: u32,
    pub fwd: u8,
    pub back: u8,
    pub kmh: u8,
}

pub enum Via {
    /// Index into the points.
    Point(u32),
    /// OSM id of one way between the two junctions.
    Way(i64),
}

/// A turn restriction; `kind` is the OSM value.
pub struct Turn {
    pub kind: String,
    pub from: Vec<i64>,
    pub via: Via,
    pub to: Vec<i64>,
}

pub struct Graph {
    pub bans: Vec<[u32; 2]>,
    pub long_bans: Vec<[u32; 3]>,
    pub nodes: Vec<Pt>,
    pub first_out: Vec<u32>,
    pub edges: Vec<Edge>,
    pub geom: Vec<Pt>,
}

fn has_twin(g: &Graph, from: u32, i: u32) -> bool {
    let e = &g.edges[i as usize];
    let r = g.first_out[e.to as usize] as usize..g.first_out[e.to as usize + 1] as usize;
    g.edges[r].iter().any(|o| {
        o.to == from
            && o.is_reverse_of(e)
    })
}

/// Builds the routing graph. Each mode keeps only its largest strongly connected part,
/// so any two points a mode can snap to have a route in both directions.
pub fn graph(
    roads: &[Road],
    points: &[Pt],
    signal: impl Fn(u32) -> bool,
    blocked: impl Fn(u32) -> bool,
    turns: &[Turn],
) -> Graph {
    let mut uses: HashMap<u32, u32> = HashMap::new();
    for r in roads {
        for (i, &n) in r.nodes.iter().enumerate() {
            let end = i == 0 || i + 1 == r.nodes.len();
            *uses.entry(n).or_default() += 1 + end as u32;
        }
    }
    let mut ids: HashMap<u32, u32> = HashMap::new();
    let mut nodes = Vec::new();
    let mut geom = Vec::new();
    let mut list: Vec<(u32, Edge, i64)> = Vec::new();
    for r in roads {
        let mut start = 0;
        for i in 1..r.nodes.len() {
            // Cut at junctions, and before the u16 point count can overflow.
            if uses[&r.nodes[i]] < 2 && i - start < 60_000 {
                continue;
            }
            let piece = &r.nodes[start..=i];
            start = i;
            let len: f64 = piece.windows(2).map(|w| points[w[0] as usize].dist(points[w[1] as usize])).sum();
            let mut id = |n: u32| {
                *ids.entry(n).or_insert_with(|| {
                    nodes.push(points[n as usize]);
                    nodes.len() as u32 - 1
                })
            };
            let (a, b) = (id(piece[0]), id(piece[piece.len() - 1]));
            let at = geom.len() as u32;
            geom.extend(piece[1..piece.len() - 1].iter().map(|&n| points[n as usize]));
            let car = if piece.iter().any(|&n| blocked(n)) { !CAR } else { !0 };
            let edge = |to, flags: u8, signals: usize| Edge {
                to,
                len_cm: (len * 100.0).round() as u32,
                name: r.name,
                geom: at,
                geom_n: (piece.len() - 2) as u16,
                flags,
                kmh: r.kmh.max(1),
                signals: signals as u32,
            };
            let lights = |p: &[u32]| p.iter().filter(|&&n| signal(n)).count();
            if r.fwd & car & MODES != 0 {
                list.push((a, edge(b, r.fwd & car, lights(&piece[1..])), r.way));
            }
            if r.back & car & MODES != 0 {
                list.push((b, edge(a, r.back & car | REVERSED, lights(&piece[..piece.len() - 1])), r.way));
            }
        }
    }
    list.sort_by_key(|e| e.0);
    let first_out = offsets(nodes.len(), list.iter().map(|e| e.0));
    let (mut bans, mut long_bans) = banned(&list, &first_out, &nodes, &geom, &ids, turns);

    for mode in [CAR, BIKE, FOOT] {
        let links = list.iter().filter(|e| e.1.flags & mode != 0).map(|e| (e.0, e.1.to)).collect();
        let part = largest_component(nodes.len(), links);
        for (from, e, _) in &mut list {
            if !(part[*from as usize] && part[e.to as usize]) {
                e.flags &= !mode;
            }
        }
    }
    // For cars a turn may also be banned, so road pieces must connect, not only junctions.
    // The pass above has already removed one-way traps, which would hide real dead ends here.
    let mut links = Vec::new();
    for (i, (from, e, _)) in list.iter().enumerate().filter(|(_, e)| e.1.flags & CAR != 0) {
        let next = || {
            (first_out[e.to as usize]..first_out[e.to as usize + 1]).filter(|&j| list[j as usize].1.flags & CAR != 0)
        };
        let back = |j: u32| list[j as usize].1.to == *from && list[j as usize].1.is_reverse_of(e);
        let banned = |j: u32| bans.binary_search(&[i as u32, j]).is_ok();
        let stuck = next().all(|j| back(j) || banned(j));
        links.extend(
            next()
                .filter(|&j| (stuck || !back(j)) && !banned(j))
                .map(|j| (i as u32, j)),
        );
    }
    let part = largest_component(list.len(), links);
    for (i, e) in list.iter_mut().enumerate() {
        if !part[i] {
            e.1.flags &= !CAR;
        }
    }

    // Drop pieces nobody can use, and renumber the bans to match.
    let keep: Vec<bool> = list.iter().map(|e| e.1.flags & MODES != 0).collect();
    let mut at = 0;
    let new: Vec<u32> = keep.iter().map(|&k| { at += k as u32; at.wrapping_sub(1) }).collect();
    bans.retain(|b| b.iter().all(|&i| list[i as usize].1.flags & CAR != 0));
    long_bans.retain(|b| b.iter().all(|&i| list[i as usize].1.flags & CAR != 0));
    for b in &mut long_bans {
        *b = b.map(|i| new[i as usize]);
    }
    for b in &mut bans {
        *b = b.map(|i| new[i as usize]);
    }
    let mut kept = keep.iter();
    list.retain(|_| *kept.next().unwrap());
    for i in bans.iter().map(|b| b[0]).chain(long_bans.iter().map(|b| b[1])) {
        list[i as usize].1.flags |= LIMITED;
    }
    let first_out = offsets(nodes.len(), list.iter().map(|e| e.0));
    Graph { nodes, first_out, edges: list.into_iter().map(|e| e.1).collect(), geom, bans, long_bans }
}

/// Turns restrictions into sorted (from piece, to piece) pairs, and triples for those that run
/// through a middle road.
fn banned(
    list: &[(u32, Edge, i64)],
    first_out: &[u32],
    nodes: &[Pt],
    geom: &[Pt],
    ids: &HashMap<u32, u32>,
    turns: &[Turn],
) -> (Vec<[u32; 2]>, Vec<[u32; 3]>) {
    let mut into: HashMap<u32, Vec<u32>> = HashMap::new();
    let vias: HashSet<u32> = turns
        .iter()
        .filter_map(|t| if let Via::Point(p) = &t.via { ids.get(p).copied() } else { None })
        .collect();
    for (i, (_, e, _)) in list.iter().enumerate() {
        if e.flags & CAR != 0 && vias.contains(&e.to) {
            into.entry(e.to).or_default().push(i as u32);
        }
    }
    // Change of heading at the junction, from -180 to 180, right is positive.
    let angle = |i: u32, j: u32| {
        let via = nodes[list[i as usize].1.to as usize];
        // The shape point next to the junction, seen from either end of a piece.
        let beside = |k: u32, at_end: bool| {
            let (from, e, _) = &list[k as usize];
            let mid = &geom[e.geom as usize..][..e.geom_n as usize];
            let last = at_end != (e.flags & REVERSED != 0);
            let shape = if last { mid.last() } else { mid.first() };
            shape.copied().unwrap_or(nodes[if at_end { *from } else { e.to } as usize])
        };
        (via.bearing(beside(j, false)) - beside(i, true).bearing(via) + 540.0).rem_euclid(360.0) - 180.0
    };
    let mut bans = Vec::new();
    let mut long = Vec::new();
    let mut unclear = 0;
    let mut by_way: HashMap<i64, Vec<u32>> = HashMap::new();
    for (i, e) in list.iter().enumerate().filter(|(_, e)| e.1.flags & CAR != 0) {
        by_way.entry(e.2).or_default().push(i as u32);
    }
    let cars = |w: &i64| by_way.get(w).map_or(&[][..], |v| v).iter().copied();
    for t in turns {
        let point = match t.via {
            Via::Point(p) => p,
            Via::Way(w) => {
                let before = long.len();
                for m in cars(&w).filter(|_| t.kind.starts_with("no_")) {
                    let mid = &list[m as usize];
                    for i in t.from.iter().flat_map(cars).filter(|&i| list[i as usize].1.to == mid.0) {
                        for j in t.to.iter().flat_map(cars).filter(|&j| list[j as usize].0 == mid.1.to) {
                            long.push([i, m, j]);
                        }
                    }
                }
                // The extract covers the whole country; only complain about roads in this city.
                unclear += (long.len() == before && by_way.contains_key(&w)) as u32;
                continue;
            }
        };
        let Some(&via) = ids.get(&point) else { continue };
        let out = || {
            (first_out[via as usize]..first_out[via as usize + 1]).filter(|&j| list[j as usize].1.flags & CAR != 0)
        };
        let ins = into.get(&via).map_or(&[][..], |v| v).iter().filter(|&&i| t.from.contains(&list[i as usize].2));
        let mut pairs: Vec<[u32; 2]> = ins
            .flat_map(|&i| out().filter(|&j| t.to.contains(&list[j as usize].2)).map(move |j| [i, j]))
            .collect();
        let found = !pairs.is_empty();
        // A way that runs through the junction gives several candidates; the named direction decides.
        if pairs.len() > 1 && !t.kind.ends_with("entry") && !t.kind.ends_with("exit") {
            pairs.retain(|&[i, j]| {
                let a = angle(i, j);
                if t.kind.ends_with("u_turn") {
                    a.abs() > 120.0
                } else if t.kind.ends_with("left_turn") {
                    (-170.0..-20.0).contains(&a)
                } else if t.kind.ends_with("right_turn") {
                    (20.0..170.0).contains(&a)
                } else {
                    a.abs() < 60.0
                }
            });
        }
        unclear += (found && pairs.is_empty()) as u32;
        if t.kind.starts_with("no_") {
            bans.extend(pairs);
        } else if t.kind.starts_with("only_") {
            // Turning back is left to the dead-end rule: it matters when the one allowed road is closed.
            for &[i, _] in &pairs {
                let (from, e, _) = &list[i as usize];
                let back = |j: u32| list[j as usize].1.to == *from && list[j as usize].1.is_reverse_of(e);
                bans.extend(out().filter(|&j| !back(j) && !pairs.contains(&[i, j])).map(|j| [i, j]));
            }
        }
    }
    if unclear > 0 {
        eprintln!("{unclear} turn restrictions skipped: they do not match the roads on the map");
    }
    bans.sort_unstable();
    bans.dedup();
    long.sort_unstable();
    long.dedup();
    (bans, long)
}

/// Kosaraju's algorithm with explicit stacks.
fn largest_component(n: usize, links: Vec<(u32, u32)>) -> Vec<bool> {
    let adjacency = |back: bool| {
        let mut v = links.clone();
        if back {
            v.iter_mut().for_each(|l| *l = (l.1, l.0));
        }
        v.sort_unstable();
        (offsets(n, v.iter().map(|e| e.0)), v)
    };
    let (first, out) = adjacency(false);
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    for root in 0..n as u32 {
        if std::mem::replace(&mut seen[root as usize], true) {
            continue;
        }
        let mut stack = vec![(root, first[root as usize])];
        while let Some((u, at)) = stack.last_mut() {
            if *at == first[*u as usize + 1] {
                order.push(*u);
                stack.pop();
                continue;
            }
            let v = out[*at as usize].1;
            *at += 1;
            if !std::mem::replace(&mut seen[v as usize], true) {
                stack.push((v, first[v as usize]));
            }
        }
    }
    let (first, out) = adjacency(true);
    let mut part = vec![u32::MAX; n];
    let mut best = (0, u32::MAX);
    for &root in order.iter().rev() {
        if part[root as usize] != u32::MAX {
            continue;
        }
        part[root as usize] = root;
        let (mut stack, mut size) = (vec![root], 0);
        while let Some(u) = stack.pop() {
            size += 1;
            for &(_, v) in &out[first[u as usize] as usize..first[u as usize + 1] as usize] {
                if part[v as usize] == u32::MAX {
                    part[v as usize] = root;
                    stack.push(v);
                }
            }
        }
        best = best.max((size, root));
    }
    part.iter().map(|&p| p == best.1).collect()
}
