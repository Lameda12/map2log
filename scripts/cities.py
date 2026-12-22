"""Rebuilds src/cities.json, the list of cities that can be installed with one click.

City extracts come from BBBike, cities in Kazakhstan from the Geofabrik country extract.
Run it now and then: python3 scripts/cities.py
"""
import json, pathlib, re, urllib.request
from concurrent.futures import ThreadPoolExecutor

BASE = "https://download.bbbike.org/osm/bbbike"
KZ = "https://download.geofabrik.de/asia/kazakhstan-latest.osm.pbf"
# Names that the extract spells differently from English, and what else people type.
NAMES = {
    "Antwerpen": "Antwerp|Anvers", "Bombay": "Mumbai|Bombay", "BrandenburgHavel": "Brandenburg an der Havel",
    "Bruegge": "Bruges|Brugge", "Bruessel": "Brussels|Bruxelles Brussel", "CambridgeMa": "Cambridge, Massachusetts",
    "ClermontFerrand": "Clermont-Ferrand", "Cracow": "Kraków|Cracow Krakow", "DenHaag": "The Hague|Den Haag",
    "Duesseldorf": "Düsseldorf|Dusseldorf", "FrankfurtOder": "Frankfurt (Oder)", "Genf": "Geneva|Genève Genf",
    "Gent": "Ghent|Gent", "Goerlitz": "Görlitz|Gorlitz", "Goeteborg": "Gothenburg|Göteborg", "Goettingen": "Göttingen|Gottingen",
    "Hannover": "Hanover|Hannover", "Hertogenbosch": "'s-Hertogenbosch|Den Bosch", "Kiew": "Kyiv|Киев Київ Kiev",
    "Koeln": "Cologne|Köln Koln", "Lisbon": "Lisbon|Lisboa", "Luebeck": "Lübeck|Lubeck", "Luxemburg": "Luxembourg",
    "Malmoe": "Malmö|Malmo", "Moenchengladbach": "Mönchengladbach", "Moscow": "Moscow|Москва Мәскеу",
    "Muenchen": "Munich|München", "Muenster": "Münster|Munster", "Nuernberg": "Nuremberg|Nürnberg",
    "Osnabrueck": "Osnabrück|Osnabruck", "PortlandME": "Portland, Maine", "Portland": "Portland, Oregon",
    "Prag": "Prague|Praha", "RiodeJaneiro": "Rio de Janeiro", "Ruegen": "Rügen", "Saarbruecken": "Saarbrücken",
    "Saigon": "Ho Chi Minh City|Saigon", "SanktPetersburg": "Saint Petersburg|Санкт-Петербург Питер",
    "Sarajewo": "Sarajevo", "Strassburg": "Strasbourg", "Tokyo": "Tokyo|東京 Токио", "Turin": "Turin|Torino",
    "UlanBator": "Ulaanbaatar|Ulan Bator Улаанбаатар", "WarenMueritz": "Waren (Müritz)", "Warsaw": "Warsaw|Warszawa",
    "WashingtonDC": "Washington, D.C.", "Wien": "Vienna|Wien", "Wuerzburg": "Würzburg", "Zuerich": "Zurich|Zürich",
    "NewYork": "New York|NYC Нью-Йорк", "London": "London|Лондон", "Paris": "Paris|Париж", "Berlin": "Berlin|Берлин",
    "Istanbul": "Istanbul|İstanbul Стамбул Ыстамбұл", "Beijing": "Beijing|北京 Пекин", "Seoul": "Seoul|서울 Сеул",
    "Toronto": "Toronto|Торонто", "Frankfurt": "Frankfurt am Main", "Minsk": "Minsk|Минск", "Baku": "Baku|Bakı Баку",
}
KZ_CITIES = {
    "Astana": "Астана Нур-Султан Nur-Sultan", "Almaty": "Алматы Алма-Ата", "Shymkent": "Шымкент Чимкент",
    "Karaganda": "Қарағанды Караганда Qaraghandy", "Aktobe": "Ақтөбе Актобе", "Atyrau": "Атырау", "Aktau": "Ақтау Актау",
    "Pavlodar": "Павлодар", "Kostanay": "Қостанай Костанай", "Oral": "Орал Уральск",
}


def get(url, method="GET"):
    return urllib.request.urlopen(urllib.request.Request(url, method=method, headers={"User-Agent": "map2log"}), timeout=60)


def city(key):
    name, _, aka = NAMES.get(key, re.sub(r"(?<=[a-z])(?=[A-Z])", " ", key)).partition("|")
    pts = [tuple(map(float, l.split())) for l in get(f"{BASE}/{key}/{key}.poly").read().decode().splitlines()
           if re.match(r"\s+[-\d]", l)]
    lon, lat = zip(*pts)
    url = f"{BASE}/{key}/{key}.osm.pbf"
    size = int(get(url, "HEAD").headers["Content-Length"])
    return {"id": re.sub(r"(?<=[a-z])(?=[A-Z])", "-", key).lower(), "name": name, "aka": aka, "url": url,
            "mb": round(size / 1e6), "bbox": [min(lon), min(lat), max(lon), max(lat)]}


keys = sorted(set(re.findall(r'href="([A-Z][A-Za-z]+)/"', get(f"{BASE}/").read().decode())))
with ThreadPoolExecutor(6) as pool:
    cities = list(pool.map(city, keys))
mb = round(int(get(KZ, "HEAD").headers["Content-Length"]) / 1e6)
cities += [{"id": n.lower(), "name": n, "aka": aka, "url": KZ, "mb": mb} for n, aka in KZ_CITIES.items()]
cities.sort(key=lambda c: c["name"].lower())
assert len(cities) > 200 and len({c["id"] for c in cities}) == len(cities)
out = pathlib.Path(__file__).parent.parent / "src/cities.json"
out.write_text("[\n" + ",\n".join(json.dumps(c, ensure_ascii=False) for c in cities) + "\n]\n")
print(len(cities), "cities")
