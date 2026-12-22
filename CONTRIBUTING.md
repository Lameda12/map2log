# Contributing to map2log

Thank you for helping. Small contributions are welcome, and you do not have to write code.

## Ways to help

- **Report a problem.** [Open an issue](https://github.com/Lameda12/map2log/issues/new?template=problem.yml). Say what went wrong; the rest is optional. For security problems, see [SECURITY.md](SECURITY.md) instead.
- **Fix wrong map data.** Places, streets and turn restrictions come from OpenStreetMap. Fix them at [openstreetmap.org](https://www.openstreetmap.org/fixthemap), not here. Your fix reaches map2log when the city's extract has been refreshed and you install the city again.
- **Add a language, or check one.** See [Languages in the README](README.md#languages). The test wants every text translated. Corrections from native speakers are just as useful.
- **Add a city.** See below.
- **Write code.** For anything large, open an issue first so we can agree on it. [docs/DESIGN.md](docs/DESIGN.md) explains how the program is built and why.

## Set up

You need a current [Rust](https://rustup.rs) (tested with 1.93), [Node.js](https://nodejs.org) for the tests, and `curl`.

```bash
git clone --branch dev https://github.com/Lameda12/map2log
cd map2log
cargo install --locked --path .
```

This puts `map2log` in `~/.cargo/bin`. Run it again after you change the code: the web page is built into the program too.

## Test

These two are enough for most changes:

```bash
cargo test
```
```bash
node --test tests/lang.mjs
```

The rest needs a server with the Astana map and a reports file that may be filled with test data. Keep `serve` running and use a second terminal for the tests:

```bash
map2log install astana --data /tmp/map2log-test
```
```bash
map2log serve --index /tmp/map2log-test/astana.idx --reports /tmp/map2log-test/try.jsonl
```
```bash
node --test tests/acceptance.mjs
```
```bash
node tests/restrictions.mjs
```
```bash
node tests/mcp.mjs map2log mcp --index /tmp/map2log-test/astana.idx --reports /tmp/map2log-test/try-mcp.jsonl
```
```bash
node tests/bench.mjs http://127.0.0.1:7070
```

If you changed routing, also run the check against plain Dijkstra:

```bash
MAP2LOG_INDEX=/tmp/map2log-test/astana.idx cargo test --release dijkstra -- --ignored --nocapture
```

## Add a city

The list is `src/cities.json`. Do not edit it by hand: [`scripts/cities.py`](scripts/cities.py) writes the whole file. Change the script, then run it (it needs Python 3 and the internet):

```bash
python3 scripts/cities.py
```

- **Cities on [BBBike](https://download.bbbike.org/osm/bbbike/)** are all picked up by the script. To correct a name or add other spellings people type, add a line to `NAMES`, such as `"Wien": "Vienna|Wien"`.
- **Cities in Kazakhstan** come from the Geofabrik country extract. Add a line to `KZ_CITIES` with the name and its other spellings. The name must match the city's administrative boundary in OpenStreetMap.
- **Cities anywhere else** need a new source in the script, so open an issue first. For your own use you can build one from any extract today: `map2log import <file.osm.pbf> --area <name> [--bbox west,south,east,north]`.

Install the new city and try a search and a route before you send it.

## Branches

- `main` is what people see and install. It changes only when `dev` is ready, and releases are made from it.
- `dev` is where new work is tried and tested. Start your branch from `dev`, and pick `dev` as the base of your pull request.

Only the maintainer merges.

## Pull requests

- Keep it small, and do one thing.
- Make sure the tests pass. Add one if you fix a bug or add behavior.
- Write in plain English, in the code and in the description.
- If AI helped, say so, and say that you checked the result yourself.

By taking part you agree to the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

Contributions are under the repository's license, [MITNC-1.0](LICENSE): anyone may use, change and sell the work, except Anthropic PBC and those acting for it, and copies must keep that exclusion. The LICENSE file is what counts.
