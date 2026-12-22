//! Text search over places. Cyrillic and Latin are folded into one alphabet, so
//! "Байтерек", "Baiterek" and "Bayterek" are the same token.
use crate::index::{Index, Place, Pt};
use std::collections::HashMap;

/// Splits text into folded tokens.
pub fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        let mut s = String::new();
        for c in word.chars() {
            let one = match c {
                'а' | 'ә' | 'ä' | 'á' => "a",
                'б' => "b",
                'в' | 'w' => "v",
                'г' | 'ғ' | 'ğ' => "g",
                'д' => "d",
                'е' | 'ё' | 'э' | 'é' => "e",
                'ж' | 'j' => "zh",
                'з' => "z",
                'и' | 'й' | 'ы' | 'і' | 'ı' | 'y' => "i",
                'к' | 'қ' | 'q' => "k",
                'л' => "l",
                'м' => "m",
                'н' | 'ң' | 'ñ' => "n",
                'о' | 'ө' | 'ö' => "o",
                'п' => "p",
                'р' => "r",
                'с' => "s",
                'т' => "t",
                'у' | 'ұ' | 'ү' | 'ü' | 'ū' => "u",
                'ф' => "f",
                'х' | 'һ' => "h",
                'ц' => "ts",
                'ч' => "ch",
                'ш' | 'щ' | 'ş' => "sh",
                'ю' => "iu",
                'я' => "ia",
                'x' => "ks",
                'ъ' | 'ь' | '\u{307}' => "",
                c => {
                    s.push(c);
                    continue;
                }
            };
            s.push_str(one);
        }
        let s = match s.replace("kh", "h").as_str() {
            "rd" => "road".into(),
            "blvd" => "boulevard".into(),
            "hvi" => "highvai".into(),
            "pkvi" => "parkvai".into(),
            s => s.to_string(),
        };
        // Japanese and Chinese have no spaces, so index overlapping pairs of characters.
        let chars: Vec<char> = s.chars().collect();
        for run in chars.chunk_by(|a, b| is_cjk(*a) == is_cjk(*b)) {
            if is_cjk(run[0]) && run.len() > 1 {
                out.extend(run.windows(2).map(|w| w.iter().collect::<String>()));
            } else {
                out.push(run.iter().collect());
            }
        }
    }
    out
}

pub fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3005}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}')
}

/// Words people type for a category, indexed next to the OSM value.
pub fn category_words(category: &str) -> &'static str {
    match category {
        "pharmacy" => "аптека дәріхана",
        "cafe" => "кафе кофейня coffee кофе",
        "restaurant" => "ресторан мейрамхана",
        "fast_food" => "фастфуд",
        "bar" | "pub" => "бар паб",
        "bank" => "банк",
        "atm" => "банкомат",
        "fuel" => "азс заправка бензин жанармай gas petrol",
        "charging_station" => "зарядка электрозаправка ev",
        "hospital" => "больница аурухана",
        "clinic" | "doctors" => "клиника поликлиника емхана врач",
        "dentist" => "стоматология тіс",
        "supermarket" | "convenience" => "супермаркет магазин продукты дүкен grocery",
        "mall" => "торговый центр трц тц",
        "school" => "школа мектеп",
        "kindergarten" => "детский сад балабақша",
        "university" | "college" => "университет колледж",
        "hotel" => "гостиница отель қонақүй",
        "hostel" => "хостел",
        "parking" => "парковка стоянка тұрақ",
        "toilets" => "туалет дәретхана wc",
        "police" => "полиция",
        "post_office" => "почта пошта",
        "place_of_worship" => "мечеть церковь мешіт mosque church",
        "cinema" => "кинотеатр",
        "theatre" => "театр",
        "museum" => "музей мұражай",
        "park" => "парк саябақ",
        "library" => "библиотека кітапхана",
        "bus_stop" => "остановка аялдама",
        "bus_station" => "автовокзал",
        "station" => "вокзал станция",
        "aerodrome" => "аэропорт әуежай airport",
        "hairdresser" | "beauty" => "парикмахерская салон красоты барбершоп шаштараз",
        "fitness_centre" => "фитнес спортзал gym",
        "marketplace" => "рынок базар",
        "car_repair" => "сто автосервис",
        "car_wash" => "автомойка мойка",
        "embassy" | "diplomatic" => "посольство елшілік",
        _ => "",
    }
}

pub const IN_ADDRESS: u32 = 0;
pub const IN_CATEGORY: u32 = 1;
pub const IN_NAME: u32 = 2;

#[derive(Default)]
pub struct Query<'a> {
    pub text: &'a str,
    pub category: Option<&'a str>,
    pub near: Option<Pt>,
    pub radius_m: Option<f64>,
    pub limit: usize,
    /// Only places that match every word.
    pub strict: bool,
}

pub struct Hit {
    pub place: u32,
    pub dist: Option<f64>,
    /// Matches every word of the query.
    pub full: bool,
}

pub fn pt(p: &Place) -> Pt {
    Pt { lat: p.lat, lon: p.lon }
}

pub fn search(ix: &Index, q: &Query) -> Vec<Hit> {
    // "350 5th Ave, New York, NY 10118": the map has no city or state on most addresses, so
    // leave out the last parts until something matches every word.
    let parts: Vec<&str> = q.text.split(',').collect();
    if parts.len() > 1 && parts[0].contains(|c: char| c.is_ascii_digit()) && parts[0].contains(char::is_alphabetic) {
        for n in (1..=parts.len()).rev() {
            let mut hits = lookup(ix, &Query { text: &parts[..n].join(","), strict: true, ..*q });
            if !hits.is_empty() {
                hits.iter_mut().for_each(|h| h.full = n == parts.len());
                return hits;
            }
        }
    }
    lookup(ix, q)
}

fn lookup(ix: &Index, q: &Query) -> Vec<Hit> {
    let mut words = tokens(q.text);
    let mut seen = std::collections::HashSet::new();
    words.retain(|w| seen.insert(w.clone()));
    words.truncate(8);
    let keep = |i: u32| {
        let p = &ix.places()[i as usize];
        q.category.is_none_or(|c| ix.str(p.category) == c)
            && match (q.near, q.radius_m) {
                (Some(n), Some(r)) => n.dist(pt(p)) <= r,
                _ => true,
            }
    };
    let (mut found, full): (Vec<(f64, u32)>, bool) = if words.is_empty() {
        // Category only: nearest first, or best known first when there is no position.
        let all = (0..ix.places().len() as u32).filter(|&i| keep(i)).map(|i| {
            let p = &ix.places()[i as usize];
            (q.near.map_or(p.rank as f64, |n| -n.dist(pt(p))), i)
        });
        (all.collect(), true)
    } else {
        by_text(ix, &words, q.near, q.strict, keep)
    };
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));

    let mut hits: Vec<Hit> = Vec::new();
    for (_, i) in found {
        if hits.len() == q.limit {
            break;
        }
        let p = &ix.places()[i as usize];
        // OSM often maps one place as both a node and a building.
        let twin = hits.iter().any(|h| {
            let o = &ix.places()[h.place as usize];
            o.name == p.name && o.category == p.category && pt(o).dist(pt(p)) < 60.0
        });
        if !twin {
            hits.push(Hit { place: i, dist: q.near.map(|n| n.dist(pt(p))), full });
        }
    }
    hits
}

fn by_text(
    ix: &Index,
    words: &[String],
    near: Option<Pt>,
    strict: bool,
    keep: impl Fn(u32) -> bool,
) -> (Vec<(f64, u32)>, bool) {
    let vocab = &ix.tokens()[..ix.tokens().len() - 1];
    let mut sorted = words.to_vec();
    sorted.sort();
    let mut scores: HashMap<u32, (u32, f64)> = HashMap::new(); // place -> (words matched, score)
    for w in words {
        let mut best: HashMap<u32, f64> = HashMap::new();
        let mut add = |t: usize, quality: f64| {
            let range = ix.tokens()[t].posts as usize..ix.tokens()[t + 1].posts as usize;
            for &post in &ix.posts()[range] {
                let field = match post & 3 {
                    IN_NAME => 3.0,
                    IN_CATEGORY => 3.0,
                    _ => 1.5,
                };
                let s = best.entry(post >> 2).or_default();
                *s = s.max(field * quality);
            }
        };
        let start = vocab.partition_point(|t| ix.str(t.text) < w.as_str());
        let mut t = start;
        while t < vocab.len() && ix.str(vocab[t].text).starts_with(w.as_str()) {
            let full = ix.str(vocab[t].text);
            // House 100 is not house 1001.
            let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            if !(number(w) && full[w.len()..].starts_with(|c: char| c.is_ascii_digit())) {
                add(t, if full.len() == w.len() { 1.0 } else { 0.5 + 0.3 * w.len() as f64 / full.len() as f64 });
            }
            t += 1;
        }
        let allowed = match w.len() {
            0..4 => 0,
            4..8 => 1,
            _ => 2,
        };
        if t == start && allowed > 0 && w.is_ascii() && !w.starts_with(|c: char| c.is_ascii_digit()) {
            for (t, tok) in vocab.iter().enumerate() {
                let d = edit_distance(w, ix.str(tok.text), allowed);
                if d <= allowed {
                    add(t, 0.6 - 0.15 * d as f64);
                }
            }
        }
        // A rare word says more than a common one: in "Astana airport", airport matters.
        let all = ix.places().len() as f64;
        let rarity = (1.0 + all / (best.len() as f64 + 1.0)).ln() / (1.0 + all).ln();
        for (place, s) in best {
            let e = scores.entry(place).or_default();
            e.0 += 1;
            e.1 += s * (0.5 + rarity);
        }
    }
    let most = scores.iter().filter(|(p, _)| keep(**p)).map(|(_, s)| s.0).max().unwrap_or(0);
    let need = if strict { words.len() as u32 } else { (words.len() as u32).div_ceil(2) };
    if most < need {
        return (Vec::new(), false);
    }
    let found = scores
        .into_iter()
        .filter(|(p, s)| s.0 == most && keep(*p))
        .map(|(i, (_, s))| {
            let p = &ix.places()[i as usize];
            // Prefer the closest fit, so "street 55" beats "street 55/21".
            let extra = [p.name, p.address]
                .iter()
                .filter(|s| **s != 0)
                .map(|&s| tokens(ix.str(s)).len().saturating_sub(words.len()))
                .min()
                .unwrap_or(0) as f64;
            let far = near.map_or(0.0, |n| (1.0 + n.dist(pt(p)) / 500.0).ln());
            let start = [p.name, p.name_en, p.name_ru, p.name_kk]
                .iter()
                .filter(|s| **s != 0)
                .map(|&s| same_start(&tokens(ix.str(s)), words))
                .fold(0.0, f64::max);
            // "1 Wall Street" is written "Wall Street, 1" on the map.
            let mut at = tokens(ix.str(p.address));
            at.sort();
            let start = if at == sorted { EXACT } else { start };
            (s + start - 0.15 * extra.min(6.0) + 0.3 * p.rank as f64 - 0.5 * far, i)
        })
        .collect();
    (found, most == words.len() as u32)
}

/// Bonus for a name or address that is the query, word for word.
const EXACT: f64 = 0.4;

/// Bonus for a name that is the query, or that begins like it: 新宿駅 means 新宿, not 南新宿.
/// The second part only settles near ties: any higher and "Kings Cross Mobile" beats the station.
fn same_start(name: &[String], words: &[String]) -> f64 {
    if name == words {
        EXACT
    } else if !name.is_empty() && name.iter().zip(words).all(|(a, b)| a == b) {
        0.1
    } else {
        0.0
    }
}

/// Levenshtein distance, or something above `max` when it is larger than that.
fn edit_distance(a: &str, b: &str, max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let b = b.as_bytes();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        let mut low = row[0];
        for (j, y) in b.iter().enumerate() {
            let v = (diag + (x != *y) as usize).min(row[j] + 1).min(row[j + 1] + 1);
            diag = std::mem::replace(&mut row[j + 1], v);
            low = low.min(v);
        }
        if low > max {
            return max + 1;
        }
    }
    row[b.len()]
}

/// Nearest places passing `keep`, closest first.
pub fn nearest(ix: &Index, p: Pt, max_m: f64, n: usize, keep: impl Fn(&Place) -> bool) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    ix.rings(p, max_m, |cell| {
        for i in ix.place_cells()[cell]..ix.place_cells()[cell + 1] {
            let pl = &ix.places()[i as usize];
            let d = p.dist(pt(pl));
            if d <= max_m && keep(pl) {
                let at = hits.partition_point(|h| h.dist.unwrap_or(0.0) <= d);
                hits.insert(at, Hit { place: i, dist: Some(d), full: true });
                hits.truncate(n);
            }
        }
        if hits.len() == n { hits[n - 1].dist.unwrap_or(max_m) } else { max_m }
    });
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_fold_together() {
        assert_eq!(tokens("Байтерек"), tokens("Bayterek"));
        assert_eq!(tokens("Байтерек"), tokens("Baiterek"));
        assert_eq!(tokens("Хан Шатыр"), tokens("Khan Shatyr"));
        assert_eq!(tokens("Қабанбай"), tokens("Кабанбай"));
        assert_eq!(tokens("12/1, к. 3"), ["12", "1", "k", "3"]);
        assert_eq!(tokens("Sunset Blvd"), tokens("Sunset Boulevard"));
        assert_eq!(tokens("Belt Pkwy"), tokens("Belt Parkway"));
        assert_eq!(tokens("渋谷駅 109"), ["渋谷", "谷駅", "109"]);
        assert_eq!(tokens("駅前A1"), ["駅前", "a1"]);
    }

    #[test]
    fn names_that_begin_like_the_query_win() {
        let score = |name, query| same_start(&tokens(name), &tokens(query));
        assert!(score("新宿", "新宿駅") > score("南新宿", "新宿駅"));
        assert!(score("Yonge Street", "yonge street") > score("Yonge Street Warehouse", "yonge street"));
        assert!(score("Yonge Street Warehouse", "yonge street") > score("One Yonge Street", "yonge street"));
        assert_eq!(same_start(&[], &tokens("x")), 0.0);
    }

    #[test]
    fn edit_distances() {
        assert_eq!(edit_distance("baiterek", "baiterk", 2), 1);
        assert_eq!(edit_distance("abcd", "abcd", 1), 0);
        assert!(edit_distance("abcd", "wxyz", 1) > 1);
    }
}
