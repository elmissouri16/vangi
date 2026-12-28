//! apksim's side of the inspector for the mock: the two switches, their effect on the tree, and `ui node`.

use serde_json::{Value, json};

#[derive(Clone, Default)]
pub struct Mocked {
    names: bool,
    counting: bool,
    /// The screen was composed with names on.
    named: bool,
    counted: bool,
    /// Moves with every switch, as the real revision does.
    rev: u64,
    cells: usize,
    /// A minified build: Compose shows only its accessibility nodes.
    release: bool,
}

impl Mocked {
    /// The second simulator runs a release build.
    pub fn of(port: u16) -> Self { Mocked { release: port == 7401, ..Default::default() } }
}

const COMPOSE: &str = include_str!("../../tests/fixtures/real-ui-node-compose.json");
const VIEW: &str = include_str!("../../tests/fixtures/real-ui-node-view.json");
const NO_NAMES: &str = "this app has no Compose, or a minified one (androidx.compose.ui.platform.InspectableValueKt is not there): composable names and recomposition counts cannot be had";

/// The answers of apksim 0.109.0. `None`: not one of this module's commands.
pub fn answer(m: &mut Mocked, cmd: &str) -> Option<Result<String, String>> {
    let w: Vec<&str> = cmd.split_whitespace().collect();
    m.rev += 1;
    let refused = |both: bool| Ok(format!(r#"{{"names":"unavailable"{},"note":"{NO_NAMES}"}}"#, if both { r#","recompositions":"unavailable""# } else { "" }));
    Some(match w[..] {
        ["ui", "names", _] | ["ui", "recompositions", "on"] if m.release => refused(w[1] == "recompositions"),
        ["ui", "names", "on"] => { m.names = true; Ok(r#"{"names":"on","note":"composables composed from now on carry their names and call sites; `recreate` composes the current screen again"}"#.into()) }
        ["ui", "names", "off"] => { m.names = false; Ok(r#"{"names":"off","note":"compositions made from now on keep no names"}"#.into()) }
        ["ui", "recompositions", "on"] => {
            (m.names, m.counting, m.counted) = (true, true, true);
            Ok(r#"{"recompositions":"on","names":"on","note":"counting from now; a screen composed before names were on shows its counts after `recreate`"}"#.into())
        }
        ["ui", "recompositions", "off"] => { m.counting = false; Ok(r#"{"recompositions":"off"}"#.into()) }
        ["ui", "recompositions", "reset"] => { m.counted = false; Ok(r#"{"recompositions":"on","reset":true}"#.into()) }
        ["ui", "attributes", "on"] => Ok(r#"{"attributes":"on","note":"views inflated from now on record their XML attributes: `recreate` for the current screen"}"#.into()),
        ["recreate"] => { m.named = m.names; Ok("ok".into()) }
        ["open", link] if link.starts_with("apksim://inspect") => {
            m.cells = link.split_once("cells=").and_then(|c| c.1.parse().ok()).unwrap_or(250);
            Ok("opening in dev.apksim.composeapp.InspectActivity".into())
        }
        ["ui", "node", id] => {
            m.rev -= 1; // a read
            match id.as_bytes()[0] {
                b'c' => Ok(COMPOSE.trim().replacen("\"c220\"", &format!("\"{id}\""), 1)),
                b'v' | b'w' => Ok(VIEW.trim().replacen("\"v10\"", &format!("\"{id}\""), 1)),
                _ => Err(format!("no such id: {id} (ids come from ui tree: v12 a view, c345 a Compose layout node)")),
            }
        }
        _ => { m.rev -= 1; return None }
    })
}

/// The mock's tree as apksim would send it with the switches as they are.
pub fn tree(m: &Mocked, raw: &str) -> String {
    let mut v: Value = serde_json::from_str(raw).unwrap();
    v["rev"] = json!(v["rev"].as_u64().unwrap_or(0) + m.rev);
    v["compose"] = if m.release {
        json!({"names": "unavailable", "namesNote": NO_NAMES, "recompositions": "unavailable"})
    } else {
        json!({"names": if m.names { "on" } else { "off" }, "recompositions": if m.counting { "on" } else { "off" }})
    };
    if m.names && !m.named {
        v["unavailable"] = json!(["compose names: a Compose host was composed before `ui names on` (or `ui recompositions on`): `recreate` composes it again with names"]);
    }
    let mut calls = serde_json::Map::new();
    for w in v["windows"].as_array_mut().unwrap() { dress(m, w, None, &mut calls); }
    let host = v.pointer_mut("/windows/0/children/0/children/0/children/0/children/0").unwrap();
    if m.release { host["compose"] = json!({"source": "accessibility", "note": "Compose's classes could not be read"}); }
    if m.cells > 0 {
        let list = host.pointer_mut("/children/0/children/1/children").unwrap().as_array_mut().unwrap();
        for i in 0..m.cells {
            let (y, n) = (800 + i as i64 * 40, 1000 + i * 4);
            let cell = |k: usize, tag: Value, kids: Value| json!({"id": format!("c{}", n + k), "type": "compose", "bounds": [24, y, 516, y + 36], "modifiers": ["SizeElement"], "semantics": tag, "children": kids});
            list.push(cell(0, json!({}), json!([cell(1, json!({}), json!([
                cell(2, json!({"text": format!("Cell {i}")}), json!([])), cell(3, json!({"testTag": format!("cell-{i}"), "role": "Button"}), json!([]))]))])));
        }
    }
    if m.named && m.counting {
        let counts = if m.counted { json!({"g21": [128, 0], "g20": [3, 41], "g14": [2, 1], "g90": [1, 0]}) } else { json!({}) };
        host["compose"] = json!({"source": "layout", "callsRev": 13, "calls": calls, "counts": counts});
    }
    v.to_string()
}

/// Puts text and tags where the real tree has them, and takes the names away unless they were recorded.
fn dress(m: &Mocked, v: &mut Value, around: Option<&str>, calls: &mut serde_json::Map<String, Value>) {
    let o = v.as_object_mut().unwrap();
    let id = o["id"].as_str().unwrap().to_owned();
    let mut call = None;
    if id.starts_with('c') {
        let name = o.remove("name");
        let is_text = name.as_ref().is_some_and(|n| n == "Text");
        let mut sem = serde_json::Map::new();
        for k in ["text", "testTag", "desc"] { if let Some(x) = o.remove(k) { sem.insert(k.into(), x); } }
        if sem.contains_key("testTag") { sem.insert("role".into(), json!("Button")); }
        o.insert("semantics".into(), sem.into());
        o.insert("modifiers".into(), json!([if is_text { "TextStringSimpleElement" } else { "SizeElement" }]));
        o.remove("class");
        let src = o.remove("src");
        if m.named && !m.release {
            let g = format!("g{}", &id[1..]);
            let mut c = json!({"name": name, "scope": true});
            if let Some(p) = around { c["parent"] = json!(p); }
            calls.insert(g.clone(), c);
            o.insert("name".into(), name.unwrap());
            if let Some(s) = src { o.insert("src".into(), s); }
            o.insert("call".into(), json!(g));
            call = Some(g);
        }
    }
    for k in o["children"].as_array_mut().unwrap() { dress(m, k, call.as_deref().or(around), calls); }
}
