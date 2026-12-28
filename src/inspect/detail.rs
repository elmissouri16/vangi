//! `ui node ID`, everything apksim knows of one element, sorted into short lists to read.

use serde_json::{Map, Value};

#[derive(Debug, PartialEq)]
pub struct Section { pub title: String, pub rows: Vec<(String, String)> }

#[derive(Debug, Default, PartialEq)]
pub struct Detail {
    pub sections: Vec<Section>,
    /// A view whose XML attributes were not recorded, but could be.
    pub no_attributes: bool,
}

/// The most rows of one list; a themed view may have resolved hundreds of resources.
const MOST: usize = 80;

pub fn parse(raw: &str, density: f32) -> Result<Detail, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("ui node: {e}"))?;
    let o = v.as_object().ok_or("ui node: not an object")?;
    let mut d = Detail { no_attributes: o.contains_key("attributesNote"), ..Detail::default() };
    let mut add = |title: &str, mut rows: Vec<(String, String)>| {
        rows.retain(|r| !r.1.is_empty());
        if rows.len() > MOST {
            let more = rows.len() - MOST;
            rows.truncate(MOST);
            rows.push(("…".into(), format!("{more} more")));
        }
        if !rows.is_empty() { d.sections.push(Section { title: title.to_owned(), rows }); }
    };
    // Counted off below; what is left is shown as it came, since apksim adds keys.
    let mut rest: Map<String, Value> = o.clone();
    let mut take = |k: &str| rest.remove(k).unwrap_or(Value::Null);
    for k in ["rev", "id", "type", "children", "a11y", "call", "attributesNote", "callsNote", "note"] { take(k); }

    let mut place = vec![];
    if let Some([l, t, r, b]) = four(&take("bounds")) {
        place.push(row("Bounds", format!("{l}, {t} – {r}, {b}")));
        let (w, h) = (r - l, b - t);
        let dp = |px: f64| tidy((px / density as f64 * 10.0).round() / 10.0);
        place.push(row("Size", if density > 0.0 { format!("{w} × {h} px · {} × {} dp", dp(w), dp(h)) } else { format!("{w} × {h} px") }));
    }
    take("size");
    take("measured");
    if let Some([l, t, ..]) = four(&take("frame")) { place.push(row("In its parent", format!("{l}, {t}"))); }
    for (k, label) in [("padding", "Padding"), ("scroll", "Scrolled"), ("minimumSize", "Minimum")] {
        let x = take(k);
        if x.as_array().is_some_and(|a| a.iter().any(|n| n.as_f64() != Some(0.0))) { place.push(row(label, plain(&x))); }
    }
    for (k, was) in [("placed", true), ("attached", true), ("shown", true)] {
        if take(k) == !was { place.push(row(&label(k), "no".into())); }
    }
    let seen = take("visibility");
    if seen != "visible" { place.push(row("Visibility", plain(&seen))); }
    if let Value::Object(t) = take("transform") {
        let moved = |v: &Value, rest: f64| match v { Value::Array(a) => a.iter().any(|n| n.as_f64() != Some(rest)), v => v.as_f64() != Some(rest) };
        for (k, v) in &t {
            let rest = if matches!(k.as_str(), "alpha" | "scale") { 1.0 } else { 0.0 };
            if k != "pivot" && moved(v, rest) { place.push(row(&label(k), plain(v))); }
        }
    }
    add("Place", place);

    let class = take("class");
    let mut kind = vec![row("Class", plain(&class))];
    if let Value::Array(a) = take("classes") {
        kind.push(row("Extends", a.iter().filter_map(Value::as_str).map(short).collect::<Vec<_>>().join(", ")));
    }
    for (k, label) in [("name", "Composable"), ("src", "Written at"), ("resId", "Id"), ("layout", "Layout file"), ("measurePolicy", "Measured by"), ("host", "Compose host"), ("style", "Style")] {
        let x = take(k);
        kind.push(row(label, if k == "measurePolicy" { short(&plain(&x)).to_owned() } else { plain(&x) }));
    }
    add("Source", kind);

    let mut text = vec![];
    match take("text") { Value::Object(t) => flat(&t, "", &mut text), Value::Null => {}, t => text.push(row("text", plain(&t))) }
    for k in ["hint", "desc"] { text.push(row(k, plain(&take(k)))); }
    text.retain(|r| r.1 != "false");
    let first = |k: &str| ["text", "hint", "desc", "sizeSp", "sizePx", "color", "weight", "style"].iter().position(|f| *f == k).unwrap_or(99);
    text.sort_by_key(|r| first(&r.0));
    add("Text", text);

    let mut mods = vec![];
    if let Value::Array(list) = take("modifiers") {
        for m in &list {
            let Some(m) = m.as_object() else { mods.push(row(m.as_str().unwrap_or("").trim_end_matches("Element"), "✓".into())); continue };
            let name = m.get("inspectorName").or(m.get("name")).and_then(Value::as_str).unwrap_or("?").trim_end_matches("Element").to_owned();
            // `null` is a parameter left alone.
            let values: Vec<_> = m.get("values").and_then(Value::as_object).into_iter().flatten()
                .map(|(k, v)| (k.clone(), plain(v))).filter(|(_, v)| v != "null").collect();
            match (&values[..], m.get("value")) {
                ([], Some(v)) => mods.push((name, plain(v))),
                ([], None) => mods.push((name, "✓".into())),
                ([(k, v)], _) => mods.push((name, format!("{k} {v}"))),
                _ => mods.push((name, values.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join("\n"))),
            }
        }
    }
    add("Modifiers", mods);

    let light = take("semantics");
    let (mut sem, mut actions) = (vec![], vec![]);
    match take("semanticsProperties") {
        Value::Object(p) if !p.is_empty() => for (k, v) in &p {
            match v.as_str() { Some(s) if s.starts_with("action") => actions.push(k.clone()), _ => sem.push(row(k, plain(v))) }
        },
        _ => if let Some(o) = light.as_object() { flat(o, "", &mut sem) },
    }
    if light["merges"] == true { sem.push(row("Merges", "its children’s semantics".into())); }
    if light["clears"] == true { sem.push(row("Clears", "its children’s semantics".into())); }
    sem.push(row("Actions", actions.join(", ")));
    add("Semantics", sem);

    let of = take("parametersOf");
    if let Value::Array(p) = take("parameters") {
        let rows = p.iter().map(|p| row(p["name"].as_str().unwrap_or("?"), plain(&p["value"]))).collect();
        add(&match of.as_str() { Some(n) => format!("Parameters of {n}"), None => "Parameters".into() }, rows);
    }
    take("parametersNote");

    if let Value::Array(calls) = take("calls") {
        // The composable it is in first, then what that is in; without the libraries' own calls, unless there are no others.
        let own = |c: &Value| c["pkg"].as_str().is_some_and(|p| !["androidx.", "kotlin.", "kotlinx."].iter().any(|l| p.starts_with(l)));
        let any = calls.iter().any(own);
        let rows = calls.iter().rev().filter(|c| !any || own(c)).filter_map(|c| {
            let at = c["file"].as_str().map(|f| format!("{f}:{}", c["line"])).unwrap_or_default();
            let ran = c["compositions"].as_u64().map(|n| format!("ran {n}, skipped {}", c["skips"].as_u64().unwrap_or(0)));
            Some((c["name"].as_str()?.to_owned(), [Some(at).filter(|a| !a.is_empty()), ran].into_iter().flatten().collect::<Vec<_>>().join(" · ")))
        }).collect();
        add("Called from", rows);
    }

    if let Value::Object(p) = take("layoutParams") {
        let mut rows = vec![];
        flat(&p, "", &mut rows);
        for r in &mut rows { if r.0 == "class" { r.1 = short(&r.1).to_owned(); } }
        add("Layout parameters", rows);
    }
    for (k, title) in [("background", "Background"), ("foreground", "Foreground")] {
        match take(k) {
            Value::Object(o) => { let mut rows = vec![]; flat(&o, "", &mut rows); add(title, rows) }
            v => add(title, vec![row(title, plain(&v))]),
        }
    }
    if let Value::Object(f) = take("flags") {
        let on: Vec<_> = f.iter().filter(|(k, v)| **v == true && !matches!(k.as_str(), "enabled" | "attached" | "laidOut")).map(|(k, _)| words(k)).collect();
        let mut rows = vec![row("Is", on.join(", "))];
        if f.get("enabled") == Some(&Value::Bool(false)) { rows.push(row("Enabled", "no".into())); }
        rows.extend(f.iter().filter(|(_, v)| !v.is_boolean()).map(|(k, v)| row(&label(k), plain(v))));
        add("State", rows);
    }
    for (k, title) in [("attributes", "XML attributes"), ("attributeSources", "Attributes come from"), ("resolvedResources", "Resources used")] {
        if let Value::Object(o) = take(k) { let mut rows = vec![]; flat(&o, "", &mut rows); add(title, rows); }
    }
    let mut other = vec![];
    flat(&rest, "", &mut other);
    add("Other", other);
    Ok(d)
}

fn row(k: &str, v: String) -> (String, String) { (k.to_owned(), v) }

fn four(v: &Value) -> Option<[f64; 4]> {
    let a: Vec<f64> = v.as_array()?.iter().filter_map(Value::as_f64).collect();
    a.try_into().ok()
}

fn tidy(n: f64) -> String { if n.fract() == 0.0 { format!("{n:.0}") } else { n.to_string() } }

fn short(class: &str) -> &str { class.rsplit('.').next().unwrap_or(class) }

/// `importantForAccessibility` in words.
fn words(k: &str) -> String {
    let mut out = String::new();
    for c in k.chars() {
        if c.is_uppercase() { out.push(' '); }
        out.extend(c.to_lowercase());
    }
    out
}

fn label(k: &str) -> String {
    let w = words(k);
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A value on one line. Nothing for `null`: there is none.
fn plain(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => colour(s).unwrap_or_else(|| s.clone()),
        Value::Number(n) => n.as_f64().map(tidy).unwrap_or_else(|| n.to_string()),
        Value::Bool(b) => b.to_string(),
        Value::Array(a) => a.iter().map(plain).collect::<Vec<_>>().join(", "),
        Value::Object(o) => o.iter().map(|(k, v)| format!("{k} {}", plain(v))).collect::<Vec<_>>().join(", "),
    }
}

/// Compose writes a colour as `Color(0.18039216, 0.49019608, 0.19607843, 1.0, sRGB IEC61966-2.1)`.
fn colour(s: &str) -> Option<String> {
    let inside = s.strip_prefix("Color(")?.strip_suffix(')')?;
    let parts: Vec<&str> = inside.split(", ").collect();
    let [r, g, b, a, space] = parts[..] else { return None };
    if !space.starts_with("sRGB") { return None; }
    let byte = |s: &str| s.parse::<f32>().ok().map(|f| (f.clamp(0.0, 1.0) * 255.0).round() as u8);
    Some(format!("#{:02X}{:02X}{:02X}{:02X}", byte(a)?, byte(r)?, byte(g)?, byte(b)?))
}

fn flat(o: &Map<String, Value>, prefix: &str, out: &mut Vec<(String, String)>) {
    for (k, v) in o {
        let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        match v { Value::Object(o) => flat(o, &key, out), v => out.push((key, plain(v))) }
    }
}
