//! What `ui tree` says beside its nodes: the state of the two switches, and which composable ran how often.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;

/// A switch of apksim's, as the tree reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Switch {
    /// Not reported.
    #[default]
    Unknown,
    Off,
    On,
    /// This app cannot offer it, and why, in apksim's words.
    Unavailable(String),
}

/// A composable call: where it is written, and the call it is inside.
#[derive(Debug, PartialEq)]
pub struct Call { pub name: Option<String>, pub parent: Option<u32> }

/// Each Compose host's calls. apksim sends a host's table only when it has changed, so it is handed from
/// one tree to the next.
pub type Calls = HashMap<String, Arc<HashMap<u32, Call>>>;

/// How often a composable ran and was skipped since counting began.
#[derive(Clone, Debug, PartialEq)]
pub struct Count { pub ran: u64, pub skipped: u64, pub name: String }

#[derive(Default)]
pub struct Extra {
    pub names: Switch,
    pub counting: Switch,
    /// Names are still being read: more come with the next tree.
    pub pending: bool,
    /// The screen was composed before the switch, so it has no names until it is rebuilt.
    pub stale: bool,
    pub hosts: usize,
    /// Compose is there but was minified: apksim sees only what it publishes to accessibility.
    pub minified: bool,
    /// Pixels to a dp.
    pub density: f32,
    pub calls: Arc<Calls>,
    /// By the node's place in the tree. A call is counted at the first node inside it; of several, the busiest.
    pub counts: HashMap<u32, Count>,
    /// The node with the most.
    pub busiest: Option<u32>,
    /// There are counts, but for calls whose table is not on hand: the tree has to be read whole.
    pub lost: bool,
}

fn number(call: &str) -> Option<u32> { call.strip_prefix('g')?.parse().ok() }

/// `kept`: the calls that came with earlier trees, or `None` when this one was asked for whole.
pub fn extra(v: &Value, kept: Option<&Calls>) -> Extra {
    let c = &v["compose"];
    let switch = |k: &str, note: &str| match c[k].as_str() {
        Some("on") => Switch::On,
        Some("off") => Switch::Off,
        Some("unavailable") => Switch::Unavailable(c[note].as_str().or(c["namesNote"].as_str()).unwrap_or("this app cannot offer it").to_owned()),
        _ => Switch::Unknown,
    };
    let mut x = Extra {
        names: switch("names", "namesNote"),
        counting: switch("recompositions", "recompositionsNote"),
        pending: c["namesPending"] == true,
        stale: v["unavailable"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|s| s.contains("was composed before")),
        density: v["display"]["density"].as_f64().unwrap_or(0.0) as f32,
        ..Extra::default()
    };
    let counting = x.counting == Switch::On;
    let mut w = Walk { index: 0, calls: Calls::new(), claimed: HashSet::new(), kept, whole: kept.is_none(), counting, sources: (0, 0), x: &mut x };
    for win in v["windows"].as_array().into_iter().flatten() { w.node(win, None); }
    let (calls, (layout, other)) = (w.calls, w.sources);
    (x.hosts, x.minified) = (layout + other, layout == 0 && other > 0);
    x.calls = Arc::new(calls);
    // The first of the busiest, so that it does not jump between equals.
    x.busiest = x.counts.iter().max_by_key(|(i, c)| (c.ran, std::cmp::Reverse(**i))).map(|(i, _)| *i);
    x
}

struct Walk<'a> {
    /// Nodes are numbered in the order `parse_tree` lists them.
    index: u32,
    calls: Calls,
    /// Calls that a node before this one stands for.
    claimed: HashSet<u32>,
    kept: Option<&'a Calls>,
    whole: bool,
    counting: bool,
    /// Compose hosts read as layout nodes, and otherwise.
    sources: (usize, usize),
    x: &'a mut Extra,
}

/// The host around a node: its calls, and how often each ran.
type Host<'a> = (Arc<HashMap<u32, Call>>, &'a serde_json::Map<String, Value>);

impl<'a> Walk<'a> {
    fn node(&mut self, v: &'a Value, around: Option<&Host<'a>>) {
        let own = v["compose"].as_object().and_then(|c| self.host(v["id"].as_str().unwrap_or("?"), c));
        let host = own.as_ref().or(around);
        if let (Some(h), Some(call)) = (host, v["call"].as_str().and_then(number)) { self.count(h, call); }
        self.index += 1;
        for k in v["children"].as_array().into_iter().flatten() { self.node(k, host); }
    }

    fn host(&mut self, id: &str, c: &'a serde_json::Map<String, Value>) -> Option<Host<'a>> {
        if c.get("source").and_then(Value::as_str) == Some("layout") { self.sources.0 += 1 } else { self.sources.1 += 1 }
        // Without counts the table is of no use here: nodes carry their names themselves.
        if !self.counting { return None; }
        let table = match c.get("calls").and_then(Value::as_object) {
            Some(calls) => Some(Arc::new(calls.iter().filter_map(|(k, v)| Some((number(k)?, Call {
                name: v["name"].as_str().map(str::to_owned), parent: v["parent"].as_str().and_then(number),
            }))).collect())),
            None => self.kept.and_then(|k| k.get(id)).cloned(),
        };
        let counts = c.get("counts").and_then(Value::as_object)?;
        let Some(table) = table else { self.x.lost |= !self.whole && c.contains_key("callsRev"); return None };
        self.calls.insert(id.to_owned(), table.clone());
        (!counts.is_empty()).then_some((table, counts))
    }

    /// Goes outwards from a node's innermost call up to those the nodes around it stand for.
    fn count(&mut self, (table, counts): &Host, call: u32) {
        let (mut at, mut best): (_, Option<Count>) = (Some(call), None);
        while let Some(g) = at.filter(|g| self.claimed.insert(*g)) {
            let Some(c) = table.get(&g) else { break };
            if let Some(n) = counts.get(&format!("g{g}")) {
                let (ran, skipped) = (n[0].as_u64().unwrap_or(0), n[1].as_u64().unwrap_or(0));
                if ran > best.as_ref().map_or(0, |b| b.ran) { best = Some(Count { ran, skipped, name: c.name.clone().unwrap_or_else(|| "A composable".into()) }); }
            }
            at = c.parent;
        }
        if let Some(b) = best { self.x.counts.insert(self.index, b); }
    }
}
