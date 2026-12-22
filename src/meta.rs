//! Look up cover art and details for a title.
//!
//!  * **Steam store** - no key needed. Good for anything sold on Steam (and GOG re-releases of old games often are).
//!  * **RAWG** - optional free API key (Settings). Covers far more old/retro games, with year, genres, developer.
//!
//! Parsing is kept separate from fetching so it can be tested against saved responses.

use crate::model::Dlc;
use crate::net::{get_json, urlencode};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResult {
    pub source: &'static str,
    pub id: String,
    pub title: String,
    pub year: Option<u16>,
    pub genres: Vec<String>,
    pub developer: String,
    pub description: String,
    pub price: String,
    pub store_url: String,
    /// Small preview shown in the result list.
    pub thumb: String,
    /// Cover image URLs, best first; the first one that downloads is used.
    pub covers: Vec<String>,
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// First plausible 4-digit year in free text ("8 Nov, 1998", "2013-09-17").
pub fn parse_year(text: &str) -> Option<u16> {
    let b = text.as_bytes();
    (0..b.len().saturating_sub(3)).find_map(|i| {
        let w = &text[i..i + 4];
        let digits = w.bytes().all(|c| c.is_ascii_digit());
        let bounded = (i == 0 || !b[i - 1].is_ascii_digit()) && (i + 4 == b.len() || !b[i + 4].is_ascii_digit());
        let y: u16 = if digits && bounded { w.parse().ok()? } else { return None };
        (1970..=2100).contains(&y).then_some(y)
    })
}

/// Steam descriptions contain HTML and entities; RAWG's `description_raw` can be very long.
pub fn clean_text(html: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.chars().count() <= max_chars {
        return out;
    }
    let cut: String = out.chars().take(max_chars).collect();
    match cut.rfind(['.', '!', '?']) {
        Some(i) if i > max_chars / 2 => cut[..=i].to_string(),
        _ => format!("{}...", cut.trim_end()),
    }
}

// ------------------------------------------------------------------- Steam

fn money(p: &Value) -> String {
    let cur = s(p, "currency");
    match p.get("final").and_then(Value::as_f64) {
        Some(f) => format!("{:.2} {cur}", f / 100.0).trim().to_string(),
        None => String::new(),
    }
}

pub fn parse_steam_search(v: &Value) -> Vec<SearchResult> {
    v.get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|i| s(i, "type") == "app")
        .filter_map(|i| {
            let id = i.get("id")?.as_u64()?.to_string();
            let price = match i.get("price") {
                Some(p) => money(p),
                None => "Free / n.a.".into(),
            };
            Some(SearchResult {
                source: "Steam",
                title: s(i, "name"),
                thumb: s(i, "tiny_image"),
                covers: steam_covers(&id, ""),
                store_url: format!("https://store.steampowered.com/app/{id}"),
                price,
                id,
                ..Default::default()
            })
        })
        .collect()
}

fn steam_covers(id: &str, header: &str) -> Vec<String> {
    let mut c = vec![
        format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/library_600x900.jpg"),
        format!("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{id}/library_600x900.jpg"),
    ];
    if !header.is_empty() {
        c.push(header.to_string());
    }
    c.push(format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/header.jpg"));
    c
}

pub fn parse_steam_details(v: &Value, mut base: SearchResult) -> SearchResult {
    let Some(d) = v.get(&base.id).filter(|e| e.get("success").and_then(Value::as_bool) == Some(true)).and_then(|e| e.get("data")) else {
        return base;
    };
    if let Some(name) = d.get("name").and_then(Value::as_str) {
        base.title = name.to_string();
    }
    base.description = clean_text(&s(d, "short_description"), 600);
    base.developer = d.get("developers").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("").to_string();
    base.genres = d
        .get("genres")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| g.get("description").and_then(Value::as_str).map(String::from))
        .collect();
    base.year = d.get("release_date").and_then(|r| r.get("date")).and_then(Value::as_str).and_then(parse_year);
    if d.get("is_free").and_then(Value::as_bool) == Some(true) {
        base.price = "Free".into();
    } else if let Some(p) = d.get("price_overview") {
        let f = s(p, "final_formatted");
        base.price = if f.is_empty() { money(p) } else { f };
    }
    base.covers = steam_covers(&base.id, &s(d, "header_image"));
    base
}

/// Overridable (CAVAULT_STEAM_STORE) so lookups can be tested against a local stand-in.
fn steam_base() -> String {
    crate::net::env_any(&["CAVAULT_STEAM_STORE", "GAMELIB_STEAM_STORE"]).filter(|b| b.starts_with("http")).unwrap_or_else(|| "https://store.steampowered.com".into())
}

fn steam_search(q: &str) -> Result<Vec<SearchResult>, String> {
    let url = format!("{}/api/storesearch/?term={}&l=english&cc=US", steam_base(), urlencode(q));
    Ok(parse_steam_search(&get_json(&url)?).into_iter().take(6).collect())
}

fn steam_details(r: &SearchResult) -> Result<SearchResult, String> {
    let url = format!("{}/api/appdetails?appids={}&l=english&cc=US", steam_base(), r.id);
    Ok(parse_steam_details(&get_json(&url)?, r.clone()))
}

// -------------------------------------------------------------------- RAWG

/// RAWG serves original, often huge, screenshots; its CDN can resize on the fly.
fn rawg_resized(url: &str, width: u32) -> String {
    if url.contains("media.rawg.io/media/") && !url.contains("/media/resize/") && !url.contains("/media/crop/") {
        url.replacen("/media/", &format!("/media/resize/{width}/-/"), 1)
    } else {
        url.to_string()
    }
}

pub fn parse_rawg_search(v: &Value) -> Vec<SearchResult> {
    v.get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let id = g.get("id")?.as_u64()?.to_string();
            let img = s(g, "background_image");
            let slug = s(g, "slug");
            Some(SearchResult {
                source: "RAWG",
                title: s(g, "name"),
                year: parse_year(&s(g, "released")),
                genres: g
                    .get("genres")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.get("name").and_then(Value::as_str).map(String::from))
                    .collect(),
                thumb: if img.is_empty() { String::new() } else { rawg_resized(&img, 420) },
                covers: if img.is_empty() { vec![] } else { vec![rawg_resized(&img, 640), img] },
                store_url: if slug.is_empty() { String::new() } else { format!("https://rawg.io/games/{slug}") },
                id,
                ..Default::default()
            })
        })
        .collect()
}

pub fn parse_rawg_details(v: &Value, mut base: SearchResult) -> SearchResult {
    base.description = clean_text(&s(v, "description_raw"), 600);
    if let Some(dev) = v.get("developers").and_then(Value::as_array).and_then(|a| a.first()).and_then(|d| d.get("name")).and_then(Value::as_str) {
        base.developer = dev.to_string();
    }
    base
}

fn rawg_search(q: &str, key: &str) -> Result<Vec<SearchResult>, String> {
    let url = format!("https://api.rawg.io/api/games?key={}&search={}&page_size=6&search_precise=true", urlencode(key), urlencode(q));
    Ok(parse_rawg_search(&get_json(&url)?))
}

fn rawg_details(r: &SearchResult, key: &str) -> Result<SearchResult, String> {
    let url = format!("https://api.rawg.io/api/games/{}?key={}", r.id, urlencode(key));
    Ok(parse_rawg_details(&get_json(&url)?, r.clone()))
}

/// Searches to try for a library title, most specific first. Old games are often listed under a shorter
/// name than the folder they were installed in ("Worms Armageddon - Collector's Edition (1999)").
pub fn query_variants(name: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut push = |s: &str| {
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if s.chars().filter(|c| c.is_alphanumeric()).count() >= 2 && !out.iter().any(|o| o.eq_ignore_ascii_case(&s)) {
            out.push(s);
        }
    };
    push(name);
    // drop bracketed parts: "Doom (1993)" / "Quake [GOG]"
    let mut plain = String::new();
    let mut depth = 0;
    for c in name.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    push(&plain);
    // main title before a subtitle
    for sep in [": ", " - ", " \u{2013} "] {
        if let Some((head, _)) = plain.split_once(sep) {
            push(head);
        }
    }
    out
}

// ------------------------------------------------------------ auto matching

pub fn norm_title(s: &str) -> String {
    let n: String = s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect();
    n.strip_prefix("the").map(str::to_string).unwrap_or(n)
}

/// Pick the search result that is confidently the same game as `query`, or None.
/// Used for the unattended cover lookup, so it prefers no art over wrong art.
pub fn best_match(query: &str, results: &[SearchResult]) -> Option<usize> {
    let q = norm_title(query);
    if q.len() < 2 {
        return None;
    }
    let mut best: Option<(u8, usize)> = None;
    for (i, r) in results.iter().enumerate() {
        if r.covers.is_empty() {
            continue;
        }
        let t = norm_title(&r.title);
        let (short, long) = if q.len() <= t.len() { (q.len(), t.len()) } else { (t.len(), q.len()) };
        let score = if t == q {
            3
        } else if (t.contains(&q) || q.contains(&t)) && short * 10 >= long * 6 {
            2
        } else {
            continue;
        };
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, i));
        }
    }
    best.map(|(_, i)| i)
}

// --------------------------------------------------------------- public API

/// Search every configured provider. One provider failing does not hide the other's results.
pub fn search(query: &str, rawg_key: &str) -> Result<Vec<SearchResult>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(vec![]);
    }
    let mut results = vec![];
    let mut errors = vec![];
    if !rawg_key.trim().is_empty() {
        match rawg_search(q, rawg_key.trim()) {
            Ok(r) => results.extend(r),
            Err(e) => errors.push(format!("RAWG: {}", redact(&e, rawg_key))),
        }
    }
    match steam_search(q) {
        Ok(r) => results.extend(r),
        Err(e) => errors.push(format!("Steam: {e}")),
    }
    if results.is_empty() && !errors.is_empty() {
        Err(errors.join("; "))
    } else {
        Ok(results)
    }
}

/// Fill in description/developer/genres. Falls back to what the search already knew if the lookup fails.
pub fn details(r: &SearchResult, rawg_key: &str) -> SearchResult {
    let res = match r.source {
        "Steam" => steam_details(r),
        "RAWG" => rawg_details(r, rawg_key.trim()),
        _ => Ok(r.clone()),
    };
    res.unwrap_or_else(|_| r.clone())
}

// ------------------------------------------------------------------ DLC

/// "steam:70" / "rawg:123" for a search result (kept on the game so DLC lookups need no new search).
pub fn store_id_of(r: &SearchResult) -> String {
    if r.id.is_empty() { String::new() } else { format!("{}:{}", r.source.to_lowercase(), r.id) }
}

/// DLC app ids listed in a Steam `appdetails` response.
pub fn parse_steam_dlc_ids(v: &Value, appid: &str) -> Vec<u64> {
    v.get(appid)
        .and_then(|e| e.get("data"))
        .and_then(|d| d.get("dlc"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default()
}

pub fn parse_steam_dlc(v: &Value, appid: u64) -> Option<Dlc> {
    let d = v.get(appid.to_string())?.get("data")?;
    let name = d.get("name")?.as_str()?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let price = if d.get("is_free").and_then(Value::as_bool) == Some(true) {
        "Free".to_string()
    } else {
        d.get("price_overview").map(|p| if s(p, "final_formatted").is_empty() { money(p) } else { s(p, "final_formatted") }).unwrap_or_default()
    };
    Some(Dlc {
        name,
        owned: false,
        year: d.get("release_date").and_then(|r| r.get("date")).and_then(Value::as_str).and_then(parse_year),
        price,
        store_url: format!("https://store.steampowered.com/app/{appid}"),
        ext_id: format!("steam:{appid}"),
        cover_url: s(d, "header_image"),
    })
}

/// RAWG "additions": DLC, expansions and special editions of a game.
pub fn parse_rawg_additions(v: &Value) -> Vec<Dlc> {
    v.get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let name = s(g, "name");
            let id = g.get("id")?.as_u64()?;
            if name.is_empty() {
                return None;
            }
            let slug = s(g, "slug");
            Some(Dlc {
                name,
                owned: false,
                year: parse_year(&s(g, "released")),
                price: String::new(),
                store_url: if slug.is_empty() { String::new() } else { format!("https://rawg.io/games/{slug}") },
                ext_id: format!("rawg:{id}"),
                cover_url: s(g, "background_image"),
            })
        })
        .collect()
}

/// Look up the DLC of a game. Uses `store_id` when known, otherwise finds the game by name first.
/// Returns the DLC plus the store id that was used (to remember on the game).
pub fn find_dlc(name: &str, store_id: &str, rawg_key: &str) -> Result<(Vec<Dlc>, String), String> {
    let (source, id) = match store_id.split_once(':') {
        Some((s, i)) if !i.is_empty() => (s.to_string(), i.to_string()),
        _ => {
            let mut found = None;
            for q in query_variants(name) {
                let results = search(&q, rawg_key)?;
                if let Some(i) = best_match(&q, &results) {
                    found = Some((results[i].source.to_lowercase(), results[i].id.clone()));
                    break;
                }
            }
            found.ok_or("could not match this game in Steam or RAWG - use Find art & details first, or add its DLC by hand")?
        }
    };
    let used = format!("{source}:{id}");
    match source.as_str() {
        "steam" => {
            let url = |i: &str| format!("{}/api/appdetails?appids={i}&l=english&cc=US", steam_base());
            let ids = parse_steam_dlc_ids(&get_json(&url(&id))?, &id);
            let mut out = vec![];
            for (n, dlc_id) in ids.iter().take(40).enumerate() {
                if n > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                match get_json(&url(&dlc_id.to_string())) {
                    Ok(v) => out.extend(parse_steam_dlc(&v, *dlc_id)),
                    Err(e) if n == 0 => return Err(e),
                    Err(_) => {}
                }
            }
            Ok((out, used))
        }
        "rawg" => {
            if rawg_key.trim().is_empty() {
                return Err("this game's details came from RAWG - add your RAWG key in Settings to look up its DLC".into());
            }
            let url = format!("https://api.rawg.io/api/games/{id}/additions?key={}&page_size=40", urlencode(rawg_key.trim()));
            let v = get_json(&url).map_err(|e| redact(&e, rawg_key))?;
            Ok((parse_rawg_additions(&v), used))
        }
        other => Err(format!("unknown source {other}")),
    }
}

/// Error messages contain the request URL, which contains the API key.
fn redact(msg: &str, key: &str) -> String {
    if key.trim().is_empty() { msg.to_string() } else { msg.replace(key.trim(), "***") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn years() {
        assert_eq!(parse_year("8 Nov, 1998"), Some(1998));
        assert_eq!(parse_year("2013-09-17"), Some(2013));
        assert_eq!(parse_year("Coming soon"), None);
        assert_eq!(parse_year("build 123456"), None);
    }

    #[test]
    fn html_is_cleaned_and_truncated() {
        assert_eq!(clean_text("<b>Hi</b> &amp; welcome<br>to&nbsp;it", 100), "Hi & welcome to it");
        let long = "One sentence here. ".repeat(60);
        let t = clean_text(&long, 100);
        assert!(t.chars().count() <= 101 && t.ends_with('.'));
    }

    #[test]
    fn steam_search_fixture() {
        let v = json!({"total":2,"items":[
            {"type":"app","name":"Half-Life","id":70,"price":{"currency":"USD","initial":999,"final":999},
             "tiny_image":"https://cdn/x/capsule_231x87.jpg"},
            {"type":"sub","name":"Half-Life Bundle","id":999},
            {"type":"app","name":"Free Thing","id":5}
        ]});
        let r = parse_steam_search(&v);
        assert_eq!(r.len(), 2, "bundles are skipped");
        assert_eq!(r[0].title, "Half-Life");
        assert_eq!(r[0].price, "9.99 USD");
        assert_eq!(r[0].store_url, "https://store.steampowered.com/app/70");
        assert!(r[0].covers[0].ends_with("/70/library_600x900.jpg"));
        assert_eq!(r[1].price, "Free / n.a.");
    }

    #[test]
    fn steam_details_fixture() {
        let base = SearchResult { source: "Steam", id: "70".into(), title: "Half-Life".into(), ..Default::default() };
        let v = json!({"70":{"success":true,"data":{
            "name":"Half-Life","short_description":"Named Game of the Year &amp; more.<br>",
            "header_image":"https://cdn/header.jpg","developers":["Valve"],
            "genres":[{"id":"1","description":"Action"}],
            "release_date":{"coming_soon":false,"date":"8 Nov, 1998"},
            "is_free":false,"price_overview":{"currency":"USD","final":999,"final_formatted":"$9.99"}}}});
        let r = parse_steam_details(&v, base.clone());
        assert_eq!(r.developer, "Valve");
        assert_eq!(r.genres, ["Action"]);
        assert_eq!(r.year, Some(1998));
        assert_eq!(r.price, "$9.99");
        assert_eq!(r.description, "Named Game of the Year & more.");
        assert!(r.covers.contains(&"https://cdn/header.jpg".to_string()));
        // unsuccessful lookup leaves the base result alone
        let failed = json!({"70":{"success":false}});
        assert_eq!(parse_steam_details(&failed, base.clone()), base);
    }

    #[test]
    fn rawg_fixtures() {
        let v = json!({"results":[{"id":3498,"slug":"gta-v","name":"Grand Theft Auto V","released":"2013-09-17",
            "background_image":"https://media.rawg.io/media/games/456/abc.jpg","genres":[{"name":"Action"},{"name":"Adventure"}]},
            {"id":1,"slug":"x","name":"No Image","released":null,"background_image":null,"genres":[]}]});
        let r = parse_rawg_search(&v);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].year, Some(2013));
        assert_eq!(r[0].genres, ["Action", "Adventure"]);
        assert_eq!(r[0].thumb, "https://media.rawg.io/media/resize/420/-/games/456/abc.jpg");
        assert_eq!(r[0].covers.len(), 2);
        assert_eq!(r[0].covers[1], "https://media.rawg.io/media/games/456/abc.jpg", "original kept as fallback");
        assert!(r[1].covers.is_empty());
        let d = parse_rawg_details(&json!({"description_raw":"A big game.","developers":[{"name":"Rockstar North"}]}), r[0].clone());
        assert_eq!(d.developer, "Rockstar North");
        assert_eq!(d.description, "A big game.");
    }

    #[test]
    fn query_variants_simplify_old_style_names() {
        assert_eq!(query_variants("Quake"), ["Quake"]);
        assert_eq!(query_variants("Worms Armageddon - Collector's Edition (1999)"), ["Worms Armageddon - Collector's Edition (1999)", "Worms Armageddon - Collector's Edition", "Worms Armageddon"]);
        assert_eq!(query_variants("Dungeon Keeper: Gold [GOG]"), ["Dungeon Keeper: Gold [GOG]", "Dungeon Keeper: Gold", "Dungeon Keeper"]);
        assert_eq!(query_variants("X"), Vec::<String>::new(), "too short to search for");
    }

    #[test]
    fn auto_match_prefers_exact_and_refuses_guesses() {
        let r = |t: &str, cover: bool| SearchResult { title: t.into(), covers: if cover { vec!["u".into()] } else { vec![] }, ..Default::default() };
        let results = vec![r("Quake II", true), r("Quake", true), r("Quake Champions", true)];
        assert_eq!(best_match("Quake", &results), Some(1));
        assert_eq!(best_match("the quake", &results), Some(1));
        // "Theme Hospital" must not match a sequel-ish loose hit, and unrelated titles never match
        assert_eq!(best_match("Theme Hospital", &[r("Theme Park", true)]), None);
        assert_eq!(best_match("Worms", &[r("Worms Armageddon Collector's Edition Mega Pack", true)]), None);
        // close edition-style names do match
        assert_eq!(best_match("Half-Life 2", &[r("Half-Life 2: Episode One", true), r("Half-Life 2", true)]), Some(1));
        assert_eq!(best_match("Doom II", &[r("Doom II", false)]), None, "results without art are useless here");
        assert_eq!(best_match("X", &results), None);
    }

    #[test]
    fn dlc_fixtures() {
        let game = json!({"70": {"success": true, "data": {"name": "Half-Life", "dlc": [101, 102, "x"]}}});
        assert_eq!(parse_steam_dlc_ids(&game, "70"), [101, 102]);
        assert!(parse_steam_dlc_ids(&json!({"70": {"success": true, "data": {}}}), "70").is_empty());
        let dlc = json!({"101": {"success": true, "data": {"name": "Opposing Force", "header_image": "https://cdn/h.jpg",
            "release_date": {"date": "1 Nov, 1999"}, "price_overview": {"final_formatted": "$4.99"}}}});
        let d = parse_steam_dlc(&dlc, 101).unwrap();
        assert_eq!((d.name.as_str(), d.year, d.price.as_str(), d.ext_id.as_str()), ("Opposing Force", Some(1999), "$4.99", "steam:101"));
        assert!(!d.owned && d.store_url.ends_with("/app/101"));
        assert!(parse_steam_dlc(&json!({"101": {"success": false}}), 101).is_none());
        let free = json!({"5": {"data": {"name": "Soundtrack", "is_free": true}}});
        assert_eq!(parse_steam_dlc(&free, 5).unwrap().price, "Free");

        let rawg = json!({"results": [{"id": 9, "slug": "doom-2-hell", "name": "Hell on Earth", "released": "1994-09-30", "background_image": "https://m/x.jpg"}, {"id": 10, "name": ""}]});
        let a = parse_rawg_additions(&rawg);
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].ext_id.as_str(), a[0].year, a[0].store_url.as_str()), ("rawg:9", Some(1994), "https://rawg.io/games/doom-2-hell"));
        let r = SearchResult { source: "Steam", id: "70".into(), ..Default::default() };
        assert_eq!(store_id_of(&r), "steam:70");
        assert_eq!(store_id_of(&SearchResult::default()), "");
    }

    #[test]
    fn api_key_is_redacted_from_errors() {
        assert_eq!(redact("GET https://api.rawg.io/?key=SECRET failed", "SECRET"), "GET https://api.rawg.io/?key=*** failed");
    }
}
