//! The public list of Web-888 receivers (rx-888.com).
//!
//! It is fetched on request only, at most once in 15 minutes, by `curl`, which is part of
//! Windows: that spares the program a TLS library. Nothing about the user goes along; the
//! distances are worked out here.
//!
//! KiwiSDR's list (kiwisdr.com) opens only after a click by a person, to keep programs out. So the app
//! links to its page, and an address from there can be pasted on the Source tab.

use crate::source::kiwi::{USER_AGENT, parse_address};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WEB888_URL: &str = "https://www.rx-888.com/api/devices";
pub const WEB888_PAGE: &str = "https://www.rx-888.com/web/rx.html";
pub const KIWI_PAGE: &str = "http://kiwisdr.com/public/";
/// The list changes slowly, and the server is somebody's own.
const AGAIN: Duration = Duration::from_secs(15 * 60);
const MAX_BYTES: &str = "8388608";
const MAX_RECEIVERS: usize = 5000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// host:port
    pub address: String,
    pub name: String,
    pub antenna: String,
    pub position: Option<(f64, f64)>,
    pub users: u32,
    pub places: u32,
    /// lowest and highest frequency, Hz
    pub band: Option<(u64, u64)>,
    /// signal over noise as the receiver measured it: over everything
    pub snr: Option<f32>,
}

impl Entry {
    pub fn free(&self) -> u32 {
        self.places.saturating_sub(self.users)
    }
}

#[derive(Default)]
pub struct State {
    pub entries: Vec<Entry>,
    pub error: Option<String>,
    pub loading: bool,
    asked: Option<Instant>,
}

/// The list, filled by a thread of its own.
#[derive(Clone, Default)]
pub struct Directory(pub Arc<Mutex<State>>);

impl Directory {
    /// Fetches the list unless it is recent. `ctx` is redrawn when it is there.
    pub fn refresh(&self, ctx: &eframe::egui::Context) {
        let mut s = self.0.lock();
        // after a failure a new try is allowed sooner
        let wait = if s.error.is_some() { Duration::from_secs(20) } else { AGAIN };
        if s.loading || s.asked.is_some_and(|t| t.elapsed() < wait) {
            return;
        }
        s.loading = true;
        s.asked = Some(Instant::now());
        drop(s);
        let (state, ctx) = (self.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = fetch();
            let mut s = state.lock();
            s.loading = false;
            match r {
                Ok(e) => (s.entries, s.error) = (e, None),
                Err(e) => s.error = Some(e),
            }
            drop(s);
            ctx.request_repaint();
        });
    }
}

fn fetch() -> Result<Vec<Entry>, String> {
    let entries = web888(&get(WEB888_URL)?)?;
    if entries.is_empty() { Err("the list is empty".into()) } else { Ok(entries) }
}

fn get(url: &str) -> Result<String, String> {
    // the one of Windows by its full path, not whatever is called curl elsewhere
    let program = match std::env::var_os("SystemRoot") {
        Some(r) if cfg!(windows) => std::path::Path::new(&r).join("System32").join("curl.exe"),
        _ => "curl".into(),
    };
    let mut c = std::process::Command::new(program);
    // -q: not the user's own curl settings
    c.args(["-q", "--silent", "--show-error", "--fail", "--location", "--proto-redir", "=https"]);
    c.args(["--max-time", "25", "--max-redirs", "3", "--max-filesize", MAX_BYTES, "--user-agent", USER_AGENT]);
    c.args(["--", url]).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    let o = c.output().map_err(|e| format!("could not run curl: {e}"))?;
    if !o.status.success() {
        let why: String = String::from_utf8_lossy(&o.stderr).trim().chars().take(160).collect();
        return Err(format!("could not get the list: {why}"));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Text for the table: one line, not too long.
fn tidy(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(160).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "(51.9, 7.97)"; 0, 0 means that it isn't known.
fn position(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.trim().trim_start_matches('(').trim_end_matches(')').split_once(',')?;
    let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a.abs() <= 90.0 && b.abs() <= 180.0 && (a.abs() > 0.001 || b.abs() > 0.001)).then_some((a, b))
}

fn entry(url: &str, field: impl Fn(&str) -> Option<String>) -> Option<Entry> {
    let (host, port) = parse_address(url).ok()?;
    let number = |k: &str| field(k).and_then(|v| v.trim().parse().ok());
    let name = tidy(&field("name").unwrap_or_default());
    Some(Entry {
        address: format!("{host}:{port}"),
        name: if name.is_empty() { host } else { name },
        antenna: tidy(&field("antenna").unwrap_or_default()),
        position: field("gps").and_then(|g| position(&g)),
        users: number("users").unwrap_or(0),
        places: number("max_users").unwrap_or(0),
        band: field("bands").and_then(|b| {
            let (lo, hi) = b.split(',').next()?.split_once('-')?;
            Some((lo.trim().parse().ok()?, hi.trim().parse().ok()?))
        }),
        snr: field("snr").and_then(|v| v.split(',').next()?.trim().parse().ok()),
    })
}

/// Some receivers are listed several times.
fn unique(list: impl Iterator<Item = Entry>) -> Vec<Entry> {
    let mut seen = std::collections::HashSet::new();
    list.filter(|e| seen.insert(e.address.clone())).take(MAX_RECEIVERS).collect()
}

fn web888(json: &str) -> Result<Vec<Entry>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| "rx-888.com changed its list; open its page instead")?;
    let list = v["devices"].as_array().ok_or("rx-888.com changed its list; open its page instead")?;
    Ok(unique(list.iter().filter_map(|d| {
        let field = |k: &str| match &d[k] {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        };
        if !field("status")?.eq_ignore_ascii_case("active") {
            return None;
        }
        entry(&field("url")?, field)
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web888_list() {
        let json = r#"{"devices":[
            {"url":"http://a.example.org:8073","name":"A | Town","snr":"31,29","users":"4","max_users":"13","antenna":"Loop","status":"active","bands":"0-62000000","gps":"(51.5, 6.25)"},
            {"url":"http://a.example.org:8073","name":"A | Town","users":"4","max_users":"13","status":"active"},
            {"url":"http://b.example.org:8073","name":"off","status":"Inaccessible"},
            {"url":"https://c.example.org","name":"encrypted","status":"active"},
            {"url":"http://d.example.org:8074/","name":"","users":9,"max_users":"8","status":"active","gps":"(0.0, 0.0)"}]}"#;
        let l = web888(json).unwrap();
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!((l[0].address.as_str(), l[0].free(), l[0].position, l[0].band, l[0].snr), ("a.example.org:8073", 9, Some((51.5, 6.25)), Some((0, 62_000_000)), Some(31.0)));
        assert_eq!((l[1].name.as_str(), l[1].free(), l[1].position), ("d.example.org", 0, None));
        assert!(web888("<html>").is_err() && web888("{}").is_err());
    }
}
