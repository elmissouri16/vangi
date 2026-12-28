//! Several simulators on the stage at once. One of them is the selected one, which the panel and the menus are
//! about and whose state is `State`'s own; the others keep theirs here, each with its own frame stream. A
//! press on one selects it and is its first touch.

use crate::ctl::Trouble;
use crate::model::{Dev, Instance, Msg, Picture, Shot, State, Stream, Tree, read_info};
use crate::queue::Kind;

/// What is known of a simulator that is not selected, so that switching to it shows something at once.
#[derive(Default)]
pub struct Kept {
    pub shot: Option<(Picture, u32, u32)>,
    pub hash: u64,
    pub tree: Option<Tree>,
    pub dev: Dev,
    /// Its frames, while it is on the stage and that can be seen.
    pub(crate) stream: Option<Stream>,
    pub(crate) retry: f64,
    pub(crate) looking: bool,
    pub trouble: Option<Trouble>,
}

/// One simulator as the stage draws it, selected or not.
#[derive(Clone, Copy)]
pub struct Phone<'a> {
    pub port: u16,
    pub on: bool,
    pub shot: Option<&'a (Picture, u32, u32)>,
    pub dev: &'a Dev,
    pub trouble: Option<&'a Trouble>,
}

/// A launch adds its simulator to the stage while there are fewer than this; then it takes the selected one's place.
const CROWD: usize = 4;

impl State {
    pub fn phone(&self, port: u16) -> Option<Phone<'_>> {
        if self.selected == Some(port) { return Some(Phone { port, on: true, shot: self.shot.as_ref(), dev: &self.dev, trouble: self.trouble.as_ref() }); }
        self.stash.get(&port).map(|k| Phone { port, on: false, shot: k.shot.as_ref(), dev: &k.dev, trouble: k.trouble.as_ref() })
    }

    /// Those on the stage beside the selected one.
    fn others(&self) -> Vec<Instance> {
        self.stage.iter().filter(|p| self.selected != Some(**p)).filter_map(|p| self.instances.iter().find(|i| i.port == *p).cloned()).collect()
    }

    /// Whether anyone can see them. The selected one may have a window of its own; these are always in the console.
    fn others_seen(&self) -> bool { self.visible && self.detached.console() }

    /// Puts a simulator on the stage beside what is there, without selecting it.
    pub fn show_beside(&mut self, port: u16) {
        if self.stage.contains(&port) || !self.instances.iter().any(|i| i.port == port) { return; }
        self.stage.push(port);
        self.sync_stage();
        self.look_beside();
    }

    /// Takes one off the stage. It keeps running. The last one stays.
    pub fn take_away(&mut self, port: u16) {
        let Some(at) = self.stage.iter().position(|p| *p == port).filter(|_| self.stage.len() > 1) else { return };
        self.stage.remove(at);
        if self.selected == Some(port) { self.select(self.stage[at.min(self.stage.len() - 1)]); }
        self.sync_stage();
    }

    pub fn show_all(&mut self) { for p in self.instances.iter().map(|i| i.port).collect::<Vec<_>>() { self.show_beside(p); } }

    pub fn show_one(&mut self) {
        self.stage.retain(|p| self.selected == Some(*p));
        self.sync_stage();
    }

    /// One that was launched from here: beside the others while there is room, and selected.
    pub fn arrive(&mut self, port: u16) {
        if self.stage.len() < CROWD { self.show_beside(port); }
        self.select(port);
    }

    /// Opens the streams the stage needs and closes the rest.
    pub(crate) fn sync_stage(&mut self) {
        let (seen, others) = (self.others_seen(), self.others());
        for (p, k) in &mut self.stash { if !seen || !others.iter().any(|i| i.port == *p) { k.stream = None; } }
        for i in others {
            let now = self.now;
            let k = self.stash.entry(i.port).or_default();
            if !seen || self.sync || k.stream.is_some() || k.dev.behind.is_some() || k.trouble.is_some() || now < k.retry { continue; }
            let stream = self.open_stream(&i);
            if let Some(k) = self.stash.get_mut(&i.port) { k.stream = Some(stream); }
        }
    }

    /// Reads the settings of those beside the selected one (a lock or a permission request draws no frame), and
    /// the screen of any without a stream.
    pub(crate) fn look_beside(&mut self) {
        if !self.others_seen() { return; }
        for i in self.others() {
            let k = self.stash.entry(i.port).or_default();
            if std::mem::replace(&mut k.looking, true) { continue; }
            let stuck = k.trouble.is_some();
            let shoot = k.stream.is_none() && !stuck && (k.dev.behind.is_none() || k.shot.is_none());
            self.post(move |b| {
                let dev = if stuck && b.command(i.port, "info").is_err() { None } else { read_info(b, i.port) };
                Msg::Beside(i.port, dev, shoot.then(|| b.screenshot(&i)))
            });
        }
    }

    pub(crate) fn looked_beside(&mut self, port: u16, dev: Option<Dev>, shot: Option<Result<Shot, String>>) -> bool {
        let Some(k) = self.stash.get_mut(&port).filter(|_| self.selected != Some(port)) else { return false }; // selected since
        k.looking = false;
        let mut changed = false;
        if let Some(Ok(s)) = shot {
            if k.stream.is_none() && (s.hash != k.hash || k.shot.is_none()) { (k.hash, k.shot, changed) = (s.hash, Some(s.picture()), true); }
        }
        if let Some(dev) = dev.map(|d| d.over(&k.dev)).filter(|d| *d != k.dev) {
            k.dev = dev;
            let skin = k.dev.skin.clone();
            self.load_skin(skin.as_ref());
            self.sync_stage(); // back in front, it has frames again
            changed = true;
        }
        changed
    }

    /// Notes how each of them answered last. True when that changed.
    pub(crate) fn check_beside(&mut self) -> bool {
        if self.stage.len() < 2 { return false; }
        let mut changed = false;
        for p in &self.stage {
            let Some(k) = self.stash.get_mut(p).filter(|_| self.selected != Some(*p)) else { continue };
            let now = self.backend.trouble(*p);
            if now == k.trouble { continue; }
            if now.is_none() { k.retry = 0.0; }
            (k.trouble, changed) = (now, true);
        }
        if changed { self.sync_stage(); }
        changed
    }

    /// The wheel over one of them scrolls it where it is: passing over a screen is not choosing it.
    pub fn wheel_over(&mut self, port: u16, at: (f32, f32), dy: f32, size: (f32, f32)) {
        if self.selected == Some(port) { return self.wheel(at, dy, size); }
        let Some(k) = self.stash.get(&port).filter(|k| k.trouble.is_none() && k.dev.lease.as_deref() != Some("busy")) else { return };
        let Some((_, w, h)) = k.shot else { return };
        if let Some(cmd) = self.wheel_command((w, h), at, dy, size) { self.enqueue(port, cmd, Kind::Input); }
    }
}

#[cfg(test)]
mod tests;
