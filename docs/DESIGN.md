# map2log: design

City directory (2GIS-style) plus community road reports and report-aware routing
(Waze-style) for any city, built for AI agents first and people second. OpenStreetMap
data only. No 2GIS or Waze data, endpoints, names or branding.

## Decisions

| Choice | Why | Rejected |
|---|---|---|
| Rust, one binary | native speed, no GC, small resident memory | Go (GC heap), Node/Python (memory) |
| Flat index file, memory-mapped | instant start; OS pages in only what is used | PostGIS + Elasticsearch + OSRM: gigabytes of RAM for one city |
| A* with 8 landmarks (ALT) over road pieces in a compact (CSR) graph | exactly as good as Dijkstra, about ten times faster in a big city, and still right when reports add cost, because the estimate stays a lower bound | plain A*: 25 ms median in London; contraction hierarchies: re-customise on each report |
| Cities are installed on demand from a fixed list | nobody downloads what they do not use; only listed addresses are ever fetched | shipping maps, or taking any address |
| English in the page, other languages as files loaded on click | a new language is one file; missing texts fall back to English | all languages in the script |
| Hosted OpenFreeMap tiles + MapLibre | no tile pipeline to run | self-hosted tiles |
| Append-only JSONL report log | survives restarts, shared by the MCP and HTTP processes | a database |

There is no open live-traffic feed. Traffic is only what agents and people
report. The system never invents jams.

## Data flow

    city extract -> `map2log install` or `import` -> <folder>/<city>.idx -> mmap -> engine
                                                     <folder>/<city>.reports.jsonl <-> engine
    engines -> hub (picks the city) -> tools -> MCP over stdio  (agents)
                                             -> POST /api/<tool> (UI, scripts)

The folder is `~/.map2log`, or `--data`, or `MAP2LOG_DATA`. `--index` serves one file only.
Building runs in a separate process, one at a time, so its memory goes back to the system.

## Choosing a route

A car route has the lowest sum of time and 80 ms per metre. The second part keeps the planner
from driving twice as far to save a minute; it is never part of the reported time. Tuned on
280 pairs of New York taxi zones and checked on 280 others:

| ms per metre | routes over 35% longer than the taxis drove | typical distance error |
|---:|---:|---:|
| 0 | 26 of 280 | 7% |
| 40 | 12 of 280 | 6% |
| 80 | 7 of 280 | 6% |

Turning into a street open only to local traffic costs 15 minutes of choice, so such streets
are used only at the ends of a trip. Traffic lights count 12 s each.

## API contract

`POST /api/<tool>`, JSON object in, JSON object out. Failure: HTTP 400 `{"error": "text"}`.
`GET /api/tools` lists the tools with JSON Schemas. `GET /api/health?city=<id>` returns
`{"version","area","center":[lon,lat],"bbox":[w,s,e,n],"places","nodes","edges"}`. Same tools and arguments over MCP.
Optional output fields are omitted when unknown. Distances are metres, times seconds.

**Place**: `{id, name, name_en?, name_ru?, name_kk?, category, lat, lon, address?, phone?, hours?, website?, distance_m?}`
Translations are omitted when they equal `name`. `id` is like `n123` / `w456`. `category` is the OSM value (`cafe`, `pharmacy`, `bank`, ...).
`hours` is the raw OSM `opening_hours` string. An address-only building has category `address`.

**Report**: `{id, kind, lat, lon, road?, note?, speed_kmh?, created_at, expires_at, confirms, denies}`
`kind`: `accident | jam | hazard | roadwork | police | closure`. Times are unix seconds.

| Tool | Input | Output |
|---|---|---|
| `search` | `query?`, `category?`, `near?:{lat,lon}`, `radius_m?`, `limit?` (10, max 50). Needs query or category | `{results:[Place]}` |
| `place` | `id` | Place |
| `reverse` | `lat, lon` | `{address?, road?, nearest:[Place]}` |
| `route` | `from`, `to` (each `{lat,lon}`, a place id, or search text), `mode?` = `car`/`foot`/`bike`, `geometry?`=false, `avoid_reports?`=true | see below |
| `report` | `kind, lat, lon, note?, speed_kmh?, ttl_min?` | Report |
| `reports` | `bbox?:[w,s,e,n]` or `near?`+`radius_m?` | `{reports:[Report]}` |
| `vote_report` | `id`, `still_there: bool` | Report, or `{id, removed:true}` |
| `cities` | `query?`, `limit?` (10) | `{installed:[{id,name}], installing:[{id,name,stage,percent} or {…,stage:"failed",error}], available:[{id,name,download_mb}]}` |
| `install_city` | `city` (id or name), `update?`=false | `{id,name,stage}`; follow it with `cities` |

All but the last two take `city?`. It is needed only when several cities are installed and
the call has no coordinates that tell which one is meant.

`route` output:

    {from:{name?,lat,lon}, to:{...}, mode, distance_m, duration_s,
     delay_s,                      // part of duration_s caused by reports
     steps:[{instruction, maneuver, exit?, road?, distance_m, duration_s, lat, lon}],
     reports_on_route:[Report],
     geometry?:[[lon,lat],...]}    // only when geometry=true

`from`/`to` carry `off_road_m` when the point is over 50 m from a usable road.
`maneuver`: `depart | straight | slight_left | left | sharp_left | slight_right | right |
sharp_right | uturn | roundabout | arrive`.

Car routes obey mapped turn restrictions (`no_*`, `only_*`, through a junction or one middle
road). Cars turn back on the spot only at dead ends, including those a closure makes, and
never where a U-turn is signed as banned.

Reports affect cars only. A closure blocks its road piece, a jam slows the same road within 250 m,
an accident, roadwork or hazard adds 180, 60 or 20 s, police adds nothing. A report
goes away at `expires_at`, which a confirming vote can move later, or once `denies >= confirms + 2`.

Attribution required everywhere data is shown: `© OpenStreetMap contributors` (ODbL).

## Rebuilding the restriction list

Needs the Kazakhstan extract from Geofabrik. It is read by a separate program, not by the
importer it checks:

    cargo run --release --manifest-path tests/restrictions-extract/Cargo.toml -- kazakhstan.osm.pbf | node tests/restrictions-extract/build.mjs tests/restrictions.json
