//! Which cities are on this computer, and installing more of them from the built-in list.
//! A city is `<id>.idx` in the data folder, with its road reports in `<id>.reports.jsonl`.
use crate::tools::{Engine, Res, flag, int, text};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

/// Made by scripts/cities.py. Only addresses from this list are ever downloaded.
static CATALOG: LazyLock<Vec<Value>> =
    LazyLock::new(|| serde_json::from_str(include_str!("cities.json")).expect("cities.json is valid"));

fn s<'a>(c: &'a Value, k: &str) -> &'a str {
    c[k].as_str().unwrap_or("")
}

/// A listed city by its id or any of its names.
pub fn known(name: &str) -> Option<&'static Value> {
    let name = name.trim().to_lowercase();
    CATALOG.iter().find(|c| s(c, "id") == name).or_else(|| {
        CATALOG
            .iter()
            .find(|c| s(c, "name").to_lowercase() == name || s(c, "aka").to_lowercase().split_whitespace().any(|a| a == name))
    })
}

fn matches(c: &Value, query: &str) -> bool {
    let all = format!("{} {} {}", s(c, "id"), s(c, "name"), s(c, "aka")).to_lowercase();
    query.to_lowercase().split_whitespace().all(|w| all.contains(w))
}

#[derive(Clone, Default)]
struct Job {
    stage: &'static str,
    percent: u64,
    error: String,
}

pub struct Hub {
    dir: PathBuf,
    /// Set by --index: serve this one city and nothing else.
    fixed: Option<Arc<Engine>>,
    open: Mutex<HashMap<String, (SystemTime, Arc<Engine>)>>,
    jobs: Arc<Mutex<HashMap<String, Job>>>,
}

impl Hub {
    pub fn new(dir: PathBuf, fixed: Option<Engine>) -> Hub {
        Hub { dir, fixed: fixed.map(Arc::new), open: Default::default(), jobs: Default::default() }
    }

    fn installed(&self) -> Vec<String> {
        let files = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let mut ids: Vec<String> =
            files.filter_map(|f| f.file_name().to_str()?.strip_suffix(".idx").map(String::from)).collect();
        ids.sort();
        ids
    }

    /// Opens an installed city, again if its file was replaced by an update.
    fn engine(&self, id: &str) -> Res<Arc<Engine>> {
        let file = self.dir.join(format!("{id}.idx"));
        let made = file.metadata().and_then(|m| m.modified()).map_err(|e| format!("cannot open {id}: {e}"))?;
        let mut open = self.open.lock().map_err(|_| "internal error")?;
        if let Some((_, e)) = open.get(id).filter(|o| o.0 == made) {
            return Ok(e.clone());
        }
        let e = Arc::new(Engine::open(&file, &self.dir.join(format!("{id}.reports.jsonl")))?);
        open.insert(id.into(), (made, e.clone()));
        Ok(e)
    }

    /// The city a call is about: the one named, the only one there is, or the one that
    /// contains the coordinates given.
    pub fn pick(&self, a: &Value) -> Res<Arc<Engine>> {
        if let Some(e) = &self.fixed {
            return Ok(e.clone());
        }
        let ids = self.installed();
        if let Some(name) = text(a, "city", 60)? {
            // Only names found in the folder are opened, so a name cannot point elsewhere.
            let id = ids.iter().find(|i| *i == name).or_else(|| {
                let id = s(known(name)?, "id");
                ids.iter().find(|i| *i == id)
            });
            return self.engine(id.ok_or(match known(name) {
                Some(c) => format!("{} is not installed; call install_city with city \"{}\"", s(c, "name"), s(c, "id")),
                None => format!("no city called \"{name}\"; the cities tool lists them"),
            })?);
        }
        if let [one] = &ids[..] {
            return self.engine(one);
        }
        let at = [a, &a["near"], &a["from"], &a["to"]].into_iter().find(|v| v["lat"].is_number());
        if let Some((lat, lon)) = at.and_then(|v| Some((v["lat"].as_f64()?, v["lon"].as_f64()?))) {
            let all = ids.iter().filter_map(|i| self.engine(i).ok());
            let mut here = all.filter(|e| e.ix.meta.contains(crate::index::Pt::new(lat, lon)));
            if let (Some(e), None) = (here.next(), here.next()) {
                return Ok(e);
            }
        }
        Err(match ids.is_empty() {
            true => "no city is installed yet; call cities to see the list, then install_city".into(),
            false => format!("several cities are installed; pass city, one of: {}", ids.join(", ")),
        })
    }

    pub fn call(&self, tool: &str, a: &Value) -> Res<Value> {
        match tool {
            "cities" => self.list(a),
            "install_city" => self.install(a),
            _ => self.pick(a)?.call(tool, a),
        }
    }

    /// For the MCP greeting.
    pub fn about(&self) -> String {
        match &self.fixed {
            Some(e) => s(&e.health(), "area").into(),
            None if self.installed().is_empty() => "no city yet: call cities, then install_city".into(),
            None => self.installed().join(", "),
        }
    }

    fn list(&self, a: &Value) -> Res<Value> {
        let query = text(a, "query", 60)?.unwrap_or("");
        let limit = int(a, "limit", 1, 1000)?.unwrap_or(10) as usize;
        if let Some(e) = &self.fixed {
            let h = e.health();
            return Ok(json!({"installed": [{"id": s(&h, "area").to_lowercase(), "name": h["area"]}], "installing": [], "available": []}));
        }
        let ids = self.installed();
        let installed: Vec<Value> = ids
            .iter()
            .filter_map(|i| self.engine(i).ok().map(|e| json!({"id": i, "name": e.health()["area"]})))
            .collect();
        let jobs = self.jobs.lock().map_err(|_| "internal error")?.clone();
        let job = |(id, j): (&String, &Job)| {
            let name = known(id).map_or("", |c| s(c, "name"));
            match j.error.is_empty() {
                true => json!({"id": id, "name": name, "stage": j.stage, "percent": j.percent}),
                false => json!({"id": id, "name": name, "stage": "failed", "error": j.error}),
            }
        };
        let available: Vec<Value> = CATALOG
            .iter()
            .filter(|c| !ids.iter().any(|i| i == s(c, "id")) && matches(c, query))
            .take(limit)
            .map(|c| json!({"id": c["id"], "name": c["name"], "download_mb": c["mb"]}))
            .collect();
        Ok(json!({"installed": installed, "installing": jobs.iter().map(job).collect::<Vec<_>>(), "available": available}))
    }

    fn install(&self, a: &Value) -> Res<Value> {
        let name = text(a, "city", 60)?.ok_or("city is required")?;
        let c = known(name).ok_or(format!("no city called \"{name}\"; the cities tool lists them"))?;
        if self.fixed.is_some() {
            return Err("this server was started for one city with --index; start it without to install more".into());
        }
        let id = s(c, "id").to_string();
        if self.installed().contains(&id) && !flag(a, "update", false)? {
            return Ok(json!({"id": id, "name": c["name"], "stage": "installed"}));
        }
        {
            let mut jobs = self.jobs.lock().map_err(|_| "internal error")?;
            // Building an index takes memory, so one at a time.
            if let Some((busy, _)) = jobs.iter().find(|(_, j)| j.error.is_empty()) {
                if *busy != id {
                    return Err(format!("{busy} is being installed; try again when it is done"));
                }
                return Ok(json!({"id": id, "name": c["name"], "stage": jobs[&id].stage}));
            }
            jobs.insert(id.clone(), Job { stage: "download", ..Default::default() });
        }
        let (dir, jobs, key) = (self.dir.clone(), self.jobs.clone(), id.clone());
        std::thread::spawn(move || {
            let done = fetch(&dir, c, |stage, percent| {
                if let Ok(mut all) = jobs.lock() {
                    all.insert(key.clone(), Job { stage, percent, error: String::new() });
                }
            });
            if let Ok(mut all) = jobs.lock() {
                match done {
                    Ok(()) => drop(all.remove(&key)),
                    Err(error) => drop(all.insert(key, Job { error, ..Default::default() })),
                }
            }
        });
        Ok(json!({
            "id": id, "name": c["name"], "stage": "download", "download_mb": c["mb"],
            "note": "usually a few minutes; call cities to follow it",
        }))
    }
}

/// Downloads a listed city and builds its index, reporting (stage, percent).
pub fn fetch(dir: &Path, c: &Value, mut progress: impl FnMut(&'static str, u64)) -> Res<()> {
    let id = s(c, "id");
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let part = dir.join(format!("{id}.{}.osm.pbf.part", std::process::id()));
    let result = (|| {
        // curl ships with macOS and practically every Linux, and brings the system's certificates.
        let mut curl = Command::new("curl")
            .args(["-fsSL", "--proto", "=https", "--retry", "3", "--connect-timeout", "20", "--speed-limit", "1000", "--speed-time", "60", "-A", "map2log", "-o"])
            .arg(&part)
            .arg(s(c, "url"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run curl, which downloads the map: {e}"))?;
        let total = c["mb"].as_u64().unwrap_or(1).max(1) * 1_000_000;
        while curl.try_wait().map_err(|e| e.to_string())?.is_none() {
            progress("download", (part.metadata().map_or(0, |m| m.len()) * 100 / total).min(99));
            std::thread::sleep(Duration::from_millis(300));
        }
        finish(curl, "download failed")?;
        progress("build", 0);
        // A separate process, so that the memory it needs goes back to the system.
        let mut import = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        import.arg("import").arg(&part).args(["--area", s(c, "name"), "--index"]).arg(dir.join(format!("{id}.idx")));
        if let Some(b) = c["bbox"].as_array() {
            import.arg("--bbox").arg(b.iter().map(Value::to_string).collect::<Vec<_>>().join(","));
        }
        let child = import.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
        finish(child.map_err(|e| e.to_string())?, "building the map failed")
    })();
    let _ = std::fs::remove_file(&part);
    result
}

fn finish(child: std::process::Child, what: &str) -> Res<()> {
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    match out.status.success() {
        true => Ok(()),
        false => Err(format!("{what}: {}", String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("no reason given"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cities_are_found_by_any_name() {
        for (typed, id) in [("Tokyo", "tokyo"), ("東京", "tokyo"), ("new york", "new-york"), ("НУР-СУЛТАН", "astana"), ("münchen", "muenchen")] {
            assert_eq!(known(typed).map(|c| s(c, "id")), Some(id), "{typed}");
        }
        assert!(known("../etc/passwd").is_none() && known("").is_none());
        // Ids become file names, and only https is fetched.
        assert!(CATALOG.iter().all(|c| s(c, "id").chars().all(|x| x.is_ascii_lowercase() || x == '-')));
        assert!(CATALOG.iter().all(|c| s(c, "url").starts_with("https://")));
    }

    #[test]
    fn a_city_name_cannot_leave_the_folder() {
        let hub = Hub::new(std::env::temp_dir().join("map2log-none"), None);
        for bad in ["../astana", "/etc/passwd", "astana/../x", "astana"] {
            assert!(hub.pick(&json!({"city": bad})).is_err());
        }
        assert!(hub.call("install_city", &json!({"city": "https://example.com/x"})).is_err());
    }
}
