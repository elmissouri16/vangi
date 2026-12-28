//! Skins: the picture of a device around its screen. apksim says where a skin falls; the picture
//! itself comes from its skin store and is drawn over the live screen, camera and all.

use serde_json::Value;

use crate::model::Shot;

/// The skin an instance has on, in its own pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub name: String,
    /// The whole picture's size, turned as the display is.
    pub frame: (u32, u32),
    /// How far it is turned, counterclockwise: 0, 90, 180 or 270.
    pub turn: u16,
    /// Where the screen is in it: x, y, width, height.
    pub screen: [u32; 4],
    pub corners: u32,
}

/// One skin in apksim's store.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinInfo { pub name: String, pub title: String, pub kind: String, pub file: String }

/// `skin` answers `off; stored: a, b` or
/// `a: frame 1174x2424 px (x1.000, 0 deg), screen at 47,42 1080x2340, corners 115, cutout ...; stored: a, b`.
/// The second half is the names, as they came.
pub fn parse(raw: &str) -> Option<(Option<Skin>, String)> {
    let (now, stored) = raw.split_once("; stored: ")?;
    Some((parse_one(now), stored.to_owned()))
}

fn parse_one(now: &str) -> Option<Skin> {
    let (name, rest) = now.split_once(": frame ")?;
    // Every number in the order it comes, the scale's two halves among them.
    let n: Vec<u32> = rest.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse().ok()).collect::<Option<_>>()?;
    let [w, h, _, _, turn, x, y, sw, sh, corners, ..] = n[..] else { return None };
    if w == 0 || h == 0 || sw == 0 || sh == 0 { return None; }
    Some(Skin { name: name.to_owned(), frame: (w, h), turn: turn as u16 % 360, screen: [x, y, sw, sh], corners })
}

/// What `apksim skin list --json` prints.
pub fn parse_list(raw: &str) -> Result<Vec<SkinInfo>, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let get = |s: &Value, k: &str| s[k].as_str().unwrap_or("").to_owned();
    Ok(v.as_array().ok_or("not a list")?.iter().map(|s| SkinInfo {
        name: get(s, "name"), title: get(s, "title"), kind: get(s, "kind"),
        file: s["frame"].as_str().unwrap_or("frame.png").to_owned(),
    }).filter(|s| !s.name.is_empty()).collect())
}

/// Makes the picture ready to draw: turned, and halved (or more) while its long side stays at `long`
/// pixels or above. A full-size one is 11 MB for a phone drawn half that big.
pub fn ready(p: &Shot, turn: u16, long: u32) -> Shot {
    let by = (p.w.max(p.h) / long.max(1)).max(1);
    let (w, h) = (p.w / by, p.h / by);
    let (tw, th) = if turn % 180 == 90 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            // The mean of a square, each pixel counting for as much as it is opaque.
            let (mut sum, mut alpha) = ([0u32; 3], 0u32);
            for sy in y * by..(y + 1) * by {
                for sx in x * by..(x + 1) * by {
                    let i = ((sy * p.w + sx) * 4) as usize;
                    let a = u32::from(p.rgba[i + 3]);
                    for c in 0..3 { sum[c] += u32::from(p.rgba[i + c]) * a; }
                    alpha += a;
                }
            }
            if alpha == 0 { continue; }
            let (tx, ty) = match turn { 90 => (y, w - 1 - x), 180 => (w - 1 - x, h - 1 - y), 270 => (h - 1 - y, x), _ => (x, y) };
            let o = ((ty * tw + tx) * 4) as usize;
            for c in 0..3 { out[o + c] = (sum[c] / alpha) as u8; }
            out[o + 3] = (alpha / (by * by)) as u8;
        }
    }
    Shot::new(tw, th, out)
}
