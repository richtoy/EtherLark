//! The public lists of web receivers: Web-888 (rx-888.com) and KiwiSDR (kiwisdr.com).
//!
//! Both are fetched on request only, at most once in 15 minutes, by `curl`, which is part of
//! Windows: that spares the program a TLS library. Nothing about the user goes along; the
//! distances are worked out here.

use crate::source::kiwi::{USER_AGENT, parse_address};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WEB888_URL: &str = "https://www.rx-888.com/api/devices";
const KIWI_URL: &str = "http://kiwisdr.com/public/";
/// The lists change slowly, and the servers are somebody's own.
const AGAIN: Duration = Duration::from_secs(15 * 60);
const MAX_BYTES: &str = "8388608";
const MAX_RECEIVERS: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Web888,
    Kiwi,
}

impl List {
    pub const ALL: [List; 2] = [List::Web888, List::Kiwi];
    pub fn name(self) -> &'static str {
        match self {
            List::Web888 => "Web-888",
            List::Kiwi => "KiwiSDR",
        }
    }
    pub fn page(self) -> &'static str {
        match self {
            List::Web888 => "https://www.rx-888.com/web/rx.html",
            List::Kiwi => KIWI_URL,
        }
    }
}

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

/// One of the two lists, filled by a thread of its own.
#[derive(Clone, Default)]
pub struct Directory(pub Arc<Mutex<State>>);

impl Directory {
    /// Fetches the list unless it is recent. `ctx` is redrawn when it is there.
    pub fn refresh(&self, list: List, ctx: &eframe::egui::Context) {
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
            let r = fetch(list);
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

fn fetch(list: List) -> Result<Vec<Entry>, String> {
    let entries = match list {
        List::Web888 => web888(&get(WEB888_URL, None)?)?,
        List::Kiwi => {
            // the first answer is a page with a key; showing the key once opens the list
            let key = kiwi_key(&get(KIWI_URL, None)?).ok_or("kiwisdr.com changed its list; open its page instead")?;
            get(KIWI_URL, Some(&format!("x-kiwi-auth: {key}")))?;
            kiwi(&get(KIWI_URL, None)?)
        }
    };
    if entries.is_empty() { Err("the list is empty".into()) } else { Ok(entries) }
}

fn get(url: &str, header: Option<&str>) -> Result<String, String> {
    // the one of Windows by its full path, not whatever is called curl elsewhere
    let program = match std::env::var_os("SystemRoot") {
        Some(r) if cfg!(windows) => std::path::Path::new(&r).join("System32").join("curl.exe"),
        _ => "curl".into(),
    };
    let mut c = std::process::Command::new(program);
    // -q: not the user's own curl settings
    c.args(["-q", "--silent", "--show-error", "--fail", "--location", "--proto-redir", "=http,https"]);
    c.args(["--max-time", "25", "--max-redirs", "3", "--max-filesize", MAX_BYTES, "--user-agent", USER_AGENT]);
    if let Some(h) = header {
        c.args(["--header", h]);
    }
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

/// Puts an entry together; both lists use the same names for most things.
fn entry(url: &str, field: impl Fn(&str) -> Option<String>, places: &str) -> Option<Entry> {
    let (host, port) = parse_address(url).ok()?;
    let number = |k: &str| field(k).and_then(|v| v.trim().parse().ok());
    let name = tidy(&field("name").unwrap_or_default());
    Some(Entry {
        address: format!("{host}:{port}"),
        name: if name.is_empty() { host } else { name },
        antenna: tidy(&field("antenna").unwrap_or_default()),
        position: field("gps").and_then(|g| position(&g)),
        users: number("users").unwrap_or(0),
        places: number(places).unwrap_or(0),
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
        entry(&field("url")?, field, "max_users")
    })))
}

/// The key in the first page: `'x-kiwi-auth', '0123abcd'`.
fn kiwi_key(html: &str) -> Option<String> {
    let rest = &html[html.find("x-kiwi-auth")? + 11..];
    let rest = rest.trim_start_matches(['\'', '"', ' ', ',', '\t', '\r', '\n']);
    let key: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    (key.len() >= 4 && key.len() <= 128).then_some(key)
}

/// One `<div class='cl-entry …'>` per receiver, with its link and `<!-- key=value -->` comments.
fn kiwi(html: &str) -> Vec<Entry> {
    let blocks = html.split("cl-entry").skip(1);
    unique(blocks.filter_map(|b| {
        let mut fields = std::collections::HashMap::new();
        let mut rest = b;
        while let Some((_, r)) = rest.split_once("<!--") {
            let Some((comment, r)) = r.split_once("-->") else { break };
            for l in comment.lines() {
                if let Some((k, v)) = l.split_once('=') {
                    fields.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
            rest = r;
        }
        let is = |k: &str, v: &str| fields.get(k).is_some_and(|x| x == v);
        // an unreachable one has the class cl-err-entry as well
        if b.split("<!--").next()?.contains("cl-err-entry") || is("offline", "yes") || !(is("status", "active") || !fields.contains_key("status")) {
            return None;
        }
        let q = b.split_once("href=")?.1;
        let quote = q.chars().next().filter(|c| *c == '\'' || *c == '"')?;
        let url = q[1..].split(quote).next()?;
        // behind kiwisdr.com's proxy the address has no port: that of plain http
        let host = url.strip_prefix("http://")?.split('/').next()?;
        let url = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
        entry(&url, |k| fields.get(k).cloned(), "users_max")
    }))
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

    #[test]
    fn kiwi_list() {
        assert_eq!(kiwi_key("xhr.setRequestHeader('x-kiwi-auth', '01ab23cd');").as_deref(), Some("01ab23cd"));
        assert_eq!(kiwi_key("nothing here"), None);
        let html = "<body><div class='cl-entry cl-entry-x'>\n<!-- id=1 -->\n<!-- offline=no -->\n<!-- name=Kiwi = one -->\n<!-- users=2 -->\n<!-- users_max=4 -->\n<!-- gps=(52.1, 5.2) -->\n<a href='http://k.example.org:8073' target='_blank'>x</a></div>
            <div class='cl-entry cl-err-entry'><!-- name=broken --><a href='http://e.example.org:8073'>x</a></div>
            <div class='cl-entry'><!-- status=offline --><a href='http://o.example.org:8073'>x</a></div>
            <div class='cl-entry'><!-- status=active --><a href=\"http://123.proxy.kiwisdr.com\">x</a> <!-- never closed";
        let l = kiwi(html);
        assert_eq!(l.iter().map(|e| e.address.as_str()).collect::<Vec<_>>(), ["k.example.org:8073", "123.proxy.kiwisdr.com:80"], "{l:?}");
        assert_eq!((l[0].name.as_str(), l[0].free(), l[0].position), ("Kiwi = one", 2, Some((52.1, 5.2))));
    }
}
