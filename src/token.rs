//! The control token of an instance started with `--control-token-file FILE`: every connection to it must
//! begin with `auth TOKEN`. The token goes to that instance and nowhere else: it has no `Debug` or
//! `Display`, and messages name its file only.
//!
//! Nothing in the instance's own folder names the file, so it is looked for, only once an instance has
//! asked, in this order:
//! 1. the instance's own arguments (`-Dapksim.controlTokenFile=FILE`), when it was started cold;
//! 2. those of its launcher: a warm start hands the APK to a waiting JVM, and `apksim-client launch` stays
//!    for as long as the app runs, with the options and the APK;
//! 3. `APKSIM_CONTROL_TOKEN_FILE`, as `scripts/drive.py` reads it.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const VAR: &str = "APKSIM_CONTROL_TOKEN_FILE";
const OPTION: &str = "-Dapksim.controlTokenFile=";

#[derive(Clone)]
pub struct Token(String);

impl Token {
    /// Reads it as apksim does: one word of at least 16 characters.
    pub fn read(file: &Path) -> Result<Token, String> {
        let mut text = String::new();
        std::fs::File::open(file).and_then(|f| f.take(4096).read_to_string(&mut text)).map_err(|e| e.to_string())?;
        let t = text.trim();
        // The native stream client has room for a line of 512.
        if !(16..=500).contains(&t.len()) || t.contains(char::is_whitespace) { return Err("not a token: one word of 16 to 500 characters".into()); }
        Ok(Token(t.to_owned()))
    }

    /// Sends it as a connection's first line. The instance answers `ok`.
    pub fn present(&self, to: &mut impl Write) -> std::io::Result<()> { to.write_all(format!("auth {}\n", self.0).as_bytes()) }

    /// For the C client, which sends it itself.
    pub fn to_c(&self) -> Option<std::ffi::CString> { std::ffi::CString::new(self.0.as_str()).ok() }
}

/// The files that may hold the token of the instance `pid`. `apk`: the APK it alone runs, or `None` when
/// another instance runs it too.
pub fn files(pid: u32, apk: Option<&str>) -> Vec<PathBuf> {
    // Only this user's processes, with all of their arguments.
    let listed = Command::new("/bin/ps").args(["-xww", "-o", "pid=,args="]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let listed = listed.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut found = named(&listed, pid, apk);
    if let Some(f) = std::env::var_os(VAR).filter(|f| !f.is_empty()) { found.push(f.into()); }
    found.dedup();
    found
}

/// The file named by the arguments in `ps -o pid=,args=`'s answer.
///
/// An app can write its own `launch.info`, so it could claim another's APK to be sent that one's token.
/// Hence: a launcher counts only if one instance claims its APK and one launcher has it.
pub fn named(listed: &str, pid: u32, apk: Option<&str>) -> Vec<PathBuf> {
    let mut launchers = vec![];
    for l in listed.lines() {
        let Some((p, args)) = l.trim_start().split_once(' ') else { continue };
        if pid != 0 && p.parse() == Ok(pid) {
            if let Some(f) = option(args) { return vec![f]; }
        }
        let launcher = args.split_once(" launch ").is_some_and(|(program, _)| program.ends_with("/apksim-client"));
        if let Some(apk) = apk.filter(|_| launcher) {
            if args.contains(&format!(" {apk} ")) || args.ends_with(&format!(" {apk}")) { launchers.push(option(args)); }
        }
    }
    match &launchers[..] { [Some(f)] => vec![f.clone()], _ => vec![] }
}

/// `ps` joins arguments with spaces, and a path may have some too: it goes on until it names a file.
fn option(args: &str) -> Option<PathBuf> {
    let rest = args.split_once(OPTION)?.1;
    let ends = rest.match_indices(' ').map(|(i, _)| i).chain([rest.len()]);
    // An option after the path ends it.
    let limit = rest.find(" -").unwrap_or(rest.len());
    let first = rest.split(' ').next()?;
    ends.take_while(|i| *i <= limit).map(|i| PathBuf::from(&rest[..i])).find(|p| p.is_file()).or_else(|| Some(first.into()))
}

#[cfg(test)]
mod tests;
