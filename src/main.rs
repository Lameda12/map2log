mod cities;
mod import;
mod index;
mod reports;
mod route;
mod search;
mod server;
#[cfg(test)]
mod tests;
mod tools;

use std::path::{Path, PathBuf};

const HELP: &str = "map2log: city maps, search, directions and road reports for AI agents

  map2log cities [name]            cities on this computer and cities you can install
  map2log install <city>           download a city and build its map; again to update it
  map2log serve [--port 7070]      web page and HTTP API on http://127.0.0.1:7070
  map2log mcp                      MCP server on stdin/stdout, for agents
  map2log call <tool> '<json>'     one tool call
  map2log import <file.osm.pbf> --area <name> [--bbox west,south,east,north]
                                   build any other place from an OpenStreetMap extract
  map2log --version

Found a problem? https://github.com/Lameda12/map2log/issues/new/choose

Cities live in ~/.map2log. Change that with --data <folder> or MAP2LOG_DATA.
serve also takes --addr. For a single index file: --index <file> --reports <file>";

fn main() {
    if let Err(e) = run(std::env::args().skip(1).collect()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let (mut words, mut opts) = (Vec::new(), std::collections::HashMap::new());
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.strip_prefix("--") {
            Some(k @ ("area" | "bbox" | "data" | "index" | "reports" | "port" | "addr")) => {
                opts.insert(k.to_string(), it.next().ok_or(format!("--{k} needs a value"))?);
            }
            Some("version") => {
                println!("map2log {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some(_) => return Err(HELP.into()),
            None => words.push(a),
        }
    }
    let opt = |k: &str, default: &str| opts.get(k).cloned().unwrap_or(default.into());
    let dir = match opts.get("data").cloned().or_else(|| std::env::var("MAP2LOG_DATA").ok()) {
        Some(d) => PathBuf::from(d),
        None => std::env::home_dir().ok_or("no home folder; pass --data <folder>")?.join(".map2log"),
    };
    let hub = || -> Result<cities::Hub, String> {
        let one = match (opts.get("index"), opts.get("reports")) {
            (Some(i), r) => {
                let reports = r.map_or(Path::new(i).with_extension("reports.jsonl"), PathBuf::from);
                Some(tools::Engine::open(Path::new(i), &reports)?)
            }
            (None, Some(_)) => return Err("--reports needs --index".into()),
            _ => None,
        };
        Ok(cities::Hub::new(dir.clone(), one))
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words[..] {
        ["import", pbf] => {
            let bbox = match opts.get("bbox") {
                None => None,
                Some(b) => {
                    let v = b.split(',').map(|n| n.trim().parse::<f64>()).collect::<Result<Vec<_>, _>>();
                    match v.ok().and_then(|v| <[f64; 4]>::try_from(v).ok()) {
                        Some([w, s, e, n]) if -180.0 <= w && w < e && e <= 180.0 && -85.0 <= s && s < n && n <= 85.0 => {
                            Some([w, s, e, n])
                        }
                        _ => return Err("--bbox must be west,south,east,north in degrees".into()),
                    }
                }
            };
            let area = opts.get("area").ok_or("--area <name> is required")?;
            let id = area.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
            std::fs::create_dir_all(&dir)?;
            let index = opts.get("index").map_or(dir.join(format!("{id}.idx")), PathBuf::from);
            import::run(Path::new(pbf), area, bbox, &index)
        }
        ["install", ref name @ ..] if !name.is_empty() => {
            let name = name.join(" ");
            let c = cities::known(&name)
                .ok_or(format!("no city called \"{name}\"; `map2log cities {name}` searches, `import` takes any place"))?;
            let shown = c["name"].as_str().unwrap_or("");
            cities::fetch(&dir, c, |stage, percent| match stage {
                "download" => eprint!("\rDownloading {shown}, {} MB: {percent}% ", c["mb"]),
                _ => eprint!("\nBuilding the map... "),
            })?;
            eprintln!("done.\nOpen it with: map2log serve");
            Ok(())
        }
        ["cities", ref name @ ..] => {
            let all = hub()?.call("cities", &serde_json::json!({"query": name.join(" "), "limit": 1000}))?;
            for (title, key) in [("Installed", "installed"), ("Can be installed", "available")] {
                println!("{title}:");
                for c in all[key].as_array().into_iter().flatten() {
                    let size = c["download_mb"].as_u64().map_or(String::new(), |mb| format!("{mb} MB"));
                    println!("  {:<22} {:<28} {size}", c["id"].as_str().unwrap_or(""), c["name"].as_str().unwrap_or(""));
                }
            }
            Ok(())
        }
        ["serve"] => Ok(server::http(hub()?, &format!("{}:{}", opt("addr", "127.0.0.1"), opt("port", "7070")))?),
        ["mcp"] => Ok(server::mcp(hub()?)?),
        ["call", tool, json] => {
            println!("{:#}", hub()?.call(tool, &serde_json::from_str(json)?)?);
            Ok(())
        }
        _ => Err(HELP.into()),
    }
}
