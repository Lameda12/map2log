// Dumps raw OSM: every type=restriction relation, its member ways, all highway ways in the bbox, and their nodes.
use osmpbf::{Element, ElementReader, RelMemberType};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
fn tags<'a>(t: impl Iterator<Item = (&'a str, &'a str)>) -> Value {
    Value::Object(t.map(|(k, v)| (k.into(), v.into())).collect::<Map<_, _>>())
}
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let rd = || ElementReader::from_path(&p).unwrap();
    let mut rels = vec![];
    let mut want_w = HashSet::new();
    let mut want_n = HashSet::new();
    rd().for_each(|e| if let Element::Relation(r) = e {
        if !r.tags().any(|(k, v)| k == "type" && v.starts_with("restriction")) { return; }
        let m: Vec<_> = r.members().map(|m| {
            let t = match m.member_type { RelMemberType::Node => { want_n.insert(m.member_id); "n" }
                RelMemberType::Way => { want_w.insert(m.member_id); "w" } _ => "r" };
            json!([t, m.member_id, m.role().unwrap()])
        }).collect();
        rels.push(json!({"id": r.id(), "tags": tags(r.tags()), "m": m}));
    }).unwrap();
    let mut inb = HashSet::new();
    let mut n = |id: i64, lat: f64, lon: f64| if (50.828..=51.381).contains(&lat) && (71.188..=71.815).contains(&lon) { inb.insert(id); };
    rd().for_each(|e| match e { Element::Node(x) => n(x.id(), x.lat(), x.lon()), Element::DenseNode(x) => n(x.id(), x.lat(), x.lon()), _ => {} }).unwrap();
    let mut ways = Map::new();
    rd().for_each(|e| if let Element::Way(w) = e {
        let refs: Vec<i64> = w.refs().collect();
        if want_w.contains(&w.id()) || (w.tags().any(|(k, _)| k == "highway") && refs.iter().any(|r| inb.contains(r))) {
            want_n.extend(&refs);
            ways.insert(w.id().to_string(), json!({"t": tags(w.tags()), "n": refs}));
        }
    }).unwrap();
    let mut nodes: HashMap<String, [f64; 2]> = HashMap::new();
    let mut n = |id: i64, lat: f64, lon: f64| if want_n.contains(&id) { nodes.insert(id.to_string(), [lon, lat]); };
    rd().for_each(|e| match e { Element::Node(x) => n(x.id(), x.lat(), x.lon()), Element::DenseNode(x) => n(x.id(), x.lat(), x.lon()), _ => {} }).unwrap();
    println!("{}", json!({"rels": rels, "ways": ways, "nodes": nodes}));
}
