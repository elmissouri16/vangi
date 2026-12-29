//! A simulator that hangs, refuses or wants a token. While it does, its screen is covered, nothing is read
//! from it and no input goes to it; one question waits for it to come back, and everything goes on by itself.

use crate::ctl::Trouble;
use crate::model::{LogLine, State};
use crate::queue::Kind;

impl Trouble {
    pub fn title(&self) -> &'static str {
        match self {
            Trouble::Silent => "Not answering",
            Trouble::Gone => "Not connected",
            Trouble::Locked(_) => "Locked with a token",
        }
    }
    pub fn detail(&self) -> &str {
        match self {
            Trouble::Silent => "The app is busy or stuck. This picture is the last one; it goes on when the app answers.",
            Trouble::Gone => "The simulator refuses the connection. Trying again\u{2026}",
            Trouble::Locked(why) => why,
        }
    }
}

impl State {
    /// Notes how the selected simulator answered last. True when that changed.
    pub(crate) fn check_trouble(&mut self) -> bool {
        let now = self.selected.and_then(|p| self.backend.trouble(p));
        if now == self.trouble { return false; }
        let was = std::mem::replace(&mut self.trouble, now);
        let Some(port) = self.selected else { return true };
        match (was, &self.trouble) {
            (None, Some(_)) => {
                // Its worker may be waiting for an answer that never comes: it ends by itself, and a new one starts later.
                let lifted = self.queues.remove(&port).is_some_and(|q| q.drop_input());
                self.cut = self.touch.take().is_some() || lifted;
                (self.second, self.pinch) = (None, None);
            }
            (Some(_), None) => {
                // Reads from before may never be answered either.
                (self.inflight, self.refresh_again, self.stream_retry) = (0, false, 0.0);
                if std::mem::take(&mut self.cut) { self.enqueue(port, "touch cancel 0 0".into(), Kind::Down); }
                self.resume_view();
            }
            _ => {}
        }
        true
    }

    /// Logs a failure nobody asked for by name, unless the cover over the screen says it already or the log does.
    pub(crate) fn fault(&mut self, port: Option<u16>, cmd: &str, why: String) -> bool {
        if port.is_some_and(|p| self.backend.trouble(p).is_some()) { return false; }
        // Without its process it has quit, or `adb install` is starting it anew.
        if self.instances.iter().any(|i| Some(i.port) == port && !self.backend.running(i)) { return false; }
        let reply = Err(why);
        if self.log.iter().rev().find(|l| l.cmd == cmd).is_some_and(|l| l.reply == reply) { return false; }
        self.log.push(LogLine { cmd: cmd.to_owned(), reply });
        true
    }
}

#[cfg(test)]
mod tests;
