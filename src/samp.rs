//! `astrocrab samp`: send a table, an image or a position to the programs that are connected to a SAMP hub on this
//! computer (TOPCAT, Aladin, DS9, Astropy clients...). SAMP 1.3, Standard Profile: https://www.ivoa.net/documents/SAMP/.
//! The hub is found by its lockfile, must be on this computer, and is spoken to in XML-RPC over plain HTTP written here,
//! so that nothing else is needed. The data are not sent: the receivers are told the `file://` address of the file.
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

pub const SCHEMA: &str = "astrocrab.samp";

#[derive(clap::Args)]
pub struct Options {
    #[command(subcommand)]
    what: What,
    /// The lockfile of the hub [default: $SAMP_HUB if it is `std-lockurl:file://PATH`, else ~/.samp]
    #[arg(long, global = true, value_name = "FILE")]
    lockfile: Option<PathBuf>,
    /// Seconds to wait for each application to answer
    #[arg(long, global = true, default_value_t = 30, value_name = "SECONDS", value_parser = clap::value_parser!(u32).range(1..=600))]
    timeout: u32,
    /// Send only to the applications that have this name (`samp.name`, as `samp clients` lists it). Can be repeated
    #[arg(long, global = true, value_name = "NAME")]
    to: Vec<String>,
    /// Write the result as JSON on the standard output instead of text
    #[arg(long, global = true)]
    json: bool,
}

#[derive(clap::Subcommand)]
enum What {
    /// List the applications connected to the hub and what they listen to
    Clients,
    /// Tell the applications that listen to `table.load.votable` to load a VOTable (TOPCAT, Aladin) from a file here
    Table {
        /// A VOTable written by `astrocrab annotate --votable`, or any VOTable
        file: PathBuf,
    },
    /// Tell the applications that listen to `image.load.fits` to load a FITS image (DS9, Aladin) from a file here
    Image {
        /// A FITS image
        file: PathBuf,
    },
    /// Tell the applications that listen to `coord.pointAt.sky` to point at a position
    #[command(allow_negative_numbers = true)]
    Point {
        /// Right ascension, ICRS degrees
        ra: f64,
        /// Declination, ICRS degrees
        dec: f64,
    },
}

/// What one XML-RPC value can be in SAMP: texts, lists and maps. Numbers travel as texts.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Str(String),
    List(Vec<Val>),
    Map(BTreeMap<String, Val>),
}

impl Val {
    fn s(&self) -> &str {
        if let Val::Str(s) = self { s } else { "" }
    }
    fn get(&self, k: &str) -> Option<&Val> {
        if let Val::Map(m) = self { m.get(k) } else { None }
    }
    fn map<const N: usize>(items: [(&str, Val); N]) -> Val {
        Val::Map(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
    fn text(s: &str) -> Val {
        Val::Str(s.to_string())
    }
}

fn xml_escape(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .flat_map(|c| match c {
            '&' => "&amp;".chars().collect::<Vec<_>>(),
            '<' => "&lt;".chars().collect(),
            '>' => "&gt;".chars().collect(),
            c => vec![c],
        })
        .collect()
}

fn value_xml(v: &Val, out: &mut String) {
    out.push_str("<value>");
    match v {
        Val::Str(s) => {
            out.push_str("<string>");
            out.push_str(&xml_escape(s));
            out.push_str("</string>");
        }
        Val::List(l) => {
            out.push_str("<array><data>");
            for x in l {
                value_xml(x, out);
            }
            out.push_str("</data></array>");
        }
        Val::Map(m) => {
            out.push_str("<struct>");
            for (k, x) in m {
                out.push_str("<member><name>");
                out.push_str(&xml_escape(k));
                out.push_str("</name>");
                value_xml(x, out);
                out.push_str("</member>");
            }
            out.push_str("</struct>");
        }
    }
    out.push_str("</value>");
}

/// The body of a `methodCall`.
pub fn call_xml(method: &str, params: &[Val]) -> String {
    let mut s = format!("<?xml version=\"1.0\"?><methodCall><methodName>{}</methodName><params>", xml_escape(method));
    for p in params {
        s.push_str("<param>");
        value_xml(p, &mut s);
        s.push_str("</param>");
    }
    s.push_str("</params></methodCall>");
    s
}

fn parse_value(n: roxmltree::Node) -> Result<Val, String> {
    let Some(inner) = n.children().find(|c| c.is_element()) else {
        // `<value>text</value>` is a string
        return Ok(Val::Str(n.text().unwrap_or("").to_string()));
    };
    Ok(match inner.tag_name().name() {
        "string" => Val::Str(inner.text().unwrap_or("").to_string()),
        "int" | "i4" | "i8" | "double" | "boolean" => Val::Str(inner.text().unwrap_or("").trim().to_string()),
        "array" => {
            let data = inner.children().find(|c| c.has_tag_name("data")).ok_or("an array has no data")?;
            Val::List(data.children().filter(|c| c.has_tag_name("value")).map(parse_value).collect::<Result<_, _>>()?)
        }
        "struct" => {
            let mut m = BTreeMap::new();
            for member in inner.children().filter(|c| c.has_tag_name("member")) {
                let name = member.children().find(|c| c.has_tag_name("name")).and_then(|c| c.text()).unwrap_or("");
                let value = member.children().find(|c| c.has_tag_name("value")).ok_or("a member has no value")?;
                m.insert(name.to_string(), parse_value(value)?);
            }
            Val::Map(m)
        }
        other => return Err(format!("the hub answered with a value of type <{other}>, which SAMP does not use")),
    })
}

/// The one value of a `methodResponse`, or the fault that the hub sent.
pub fn parse_response(body: &str) -> Result<Val, String> {
    let doc = roxmltree::Document::parse_with_options(
        body,
        roxmltree::ParsingOptions { allow_dtd: false, ..Default::default() },
    )
    .map_err(|e| format!("the hub did not answer with XML-RPC: {e}"))?;
    let root = doc.root_element();
    if !root.has_tag_name("methodResponse") {
        return Err("the hub did not answer with a methodResponse".into());
    }
    if let Some(fault) = root.children().find(|c| c.has_tag_name("fault")) {
        let v = fault.children().find(|c| c.has_tag_name("value")).map(parse_value).transpose()?;
        let (code, text) = v
            .as_ref()
            .map_or(("", ""), |v| (v.get("faultCode").map_or("", Val::s), v.get("faultString").map_or("", Val::s)));
        return Err(format!(
            "the hub refused: {} ({code})",
            text.chars().filter(|c| !c.is_control()).collect::<String>()
        ));
    }
    let value = root
        .children()
        .find(|c| c.has_tag_name("params"))
        .and_then(|p| p.children().find(|c| c.has_tag_name("param")))
        .and_then(|p| p.children().find(|c| c.has_tag_name("value")))
        .ok_or("the hub's answer has no value")?;
    parse_value(value)
}

/// Where the hub is and the secret to talk to it, from a lockfile (https://www.ivoa.net/documents/SAMP/, section 3.1).
#[derive(Debug, PartialEq)]
pub struct Lock {
    pub secret: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub fn parse_lock(text: &str) -> Result<Lock, String> {
    let mut keys = BTreeMap::new();
    for l in text.lines() {
        let l = l.trim_end_matches('\r');
        if l.starts_with('#') || l.is_empty() {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            keys.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    let secret = keys.get("samp.secret").ok_or("the lockfile has no samp.secret")?.clone();
    let version = keys.get("samp.profile.version").map(String::as_str).unwrap_or("1.3");
    if !version.starts_with("1.") {
        return Err(format!("the lockfile is of SAMP profile {version}; this reads 1.x"));
    }
    let url = keys.get("samp.hub.xmlrpc.url").ok_or("the lockfile has no samp.hub.xmlrpc.url")?;
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        format!("the hub's address {url} is not plain http: only a hub on this computer is spoken to, and it does not use https")
    })?;
    let (authority, path) = rest.split_once('/').map_or((rest, "/".to_string()), |(a, p)| (a, format!("/{p}")));
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => {
            (h.trim_matches(['[', ']']).to_string(), p.parse::<u16>().map_err(|_| "the hub's port is not a number")?)
        }
        None => (authority.to_string(), 80),
    };
    let local = host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if !local {
        return Err(format!(
            "the hub is at {host}, which is not this computer: only a hub on 127.0.0.1, ::1 or localhost is used, because \
             the receivers are told the path of a file here"
        ));
    }
    Ok(Lock { secret, host, port, path })
}

fn lock_path(o: &Options) -> Result<PathBuf, String> {
    if let Some(p) = &o.lockfile {
        return Ok(p.clone());
    }
    if let Ok(v) = std::env::var("SAMP_HUB") {
        return match v.strip_prefix("std-lockurl:file://") {
            Some(p) => {
                let d = percent_decode(p);
                // `file:///C:/Users/a/.samp` is the path `C:/Users/a/.samp`, not `/C:/...`
                let b = d.as_bytes();
                let drive = cfg!(windows) && b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':';
                Ok(PathBuf::from(if drive { &d[1..] } else { &d[..] }))
            }
            None => Err("SAMP_HUB is set but is not `std-lockurl:file://PATH`: use --lockfile".into()),
        };
    }
    let home = std::env::var_os("HOME")
        .or_else(|| if cfg!(windows) { std::env::var_os("USERPROFILE") } else { None })
        .ok_or("no HOME to look for ~/.samp: use --lockfile")?;
    Ok(PathBuf::from(home).join(".samp"))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn escape_path(p: &str, out: &mut String) {
    for b in p.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => out.push(b as char),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
}

/// `file:///C:/dir/f` for an absolute local Windows path: `C:\dir\f`, `C:/dir/f` or the extended `\\?\C:\dir\f` that
/// `canonicalize` gives. A network path (`\\server\share`, `\\?\UNC\...`) is not local and is refused. Pure text, so that it is
/// checked on every platform; `file_url` uses it only on Windows, where `C:\x` is an absolute path.
pub fn windows_file_url(p: &str) -> Result<String, String> {
    let q = p.strip_prefix(r"\\?\").or_else(|| p.strip_prefix(r"\\.\")).unwrap_or(p);
    let b = q.as_bytes();
    if !(b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) {
        return Err("the path is not an absolute local path (a drive letter and a folder)".into());
    }
    let mut s = format!("file:///{}:", b[0] as char);
    escape_path(&q[2..].replace('\\', "/"), &mut s);
    Ok(s)
}

/// `file:///path` for an absolute path: every byte but unreserved ones and `/` is escaped, so a path with spaces,
/// `%`, `#` or `?` reaches the receiver whole. On Windows, `file:///C:/path`.
pub fn file_url(path: &Path) -> Result<String, String> {
    let p = path.to_str().ok_or("the path is not text")?;
    if cfg!(windows) {
        return windows_file_url(p);
    }
    if !p.starts_with('/') {
        return Err("the path is not absolute".into());
    }
    let mut s = String::from("file://");
    escape_path(p, &mut s);
    Ok(s)
}

struct Hub {
    host: String,
    port: u16,
    path: String,
    timeout: Duration,
}

impl Hub {
    fn call(&self, method: &str, params: &[Val], wait: Duration) -> Result<Val, String> {
        let body = call_xml(method, params);
        let addr = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|e| format!("{}:{}: {e}", self.host, self.port))?
            .next()
            .ok_or("no address for the hub")?;
        let mut s = TcpStream::connect_timeout(&addr, self.timeout).map_err(|e| {
            format!(
                "the hub at {}:{} does not answer ({e}): is it still running? The lockfile may be left over",
                self.host, self.port
            )
        })?;
        s.set_read_timeout(Some(wait))
            .and_then(|()| s.set_write_timeout(Some(self.timeout)))
            .map_err(|e| e.to_string())?;
        let head = format!(
            "POST {} HTTP/1.0\r\nHost: {}:{}\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.path,
            self.host,
            self.port,
            body.len()
        );
        s.write_all(head.as_bytes())
            .and_then(|()| s.write_all(body.as_bytes()))
            .map_err(|e| format!("sending to the hub: {e}"))?;
        let mut raw = vec![];
        // The answer is limited: a hub that sends more than this is not one.
        s.take(8 << 20)
            .read_to_end(&mut raw)
            .map_err(|e| format!("waiting for the hub: {e} (after {} s)", wait.as_secs()))?;
        let text = String::from_utf8_lossy(&raw);
        let (head, body) = text.split_once("\r\n\r\n").ok_or("the hub's answer is not HTTP")?;
        let status = head.lines().next().unwrap_or("");
        if !status.contains(" 200") {
            return Err(format!(
                "the hub answered `{}`",
                status.chars().filter(|c| !c.is_control()).collect::<String>()
            ));
        }
        let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
            dechunk(body)?
        } else {
            body.to_string()
        };
        parse_response(&body)
    }
}

fn dechunk(body: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let (size, tail) = rest.split_once("\r\n").ok_or("a chunked answer is cut")?;
        let n = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "a chunk has a bad size")?;
        if n == 0 {
            return Ok(out);
        }
        let chunk = tail.get(..n).ok_or("a chunked answer is cut")?;
        out.push_str(chunk);
        rest = tail.get(n..).and_then(|t| t.strip_prefix("\r\n")).ok_or("a chunked answer is cut")?;
    }
}

/// Does a subscription (`table.load.votable`, `table.*` or `*`) cover this message type?
pub fn subscribed(pattern: &str, mtype: &str) -> bool {
    pattern == mtype
        || pattern == "*"
        || pattern.strip_suffix(".*").is_some_and(|p| mtype.starts_with(p) && mtype[p.len()..].starts_with('.'))
}

struct Client {
    id: String,
    name: String,
    subscriptions: Vec<String>,
}

fn clients(hub: &Hub, key: &Val) -> Result<Vec<Client>, String> {
    let wait = hub.timeout;
    let Val::List(ids) = hub.call("samp.hub.getRegisteredClients", std::slice::from_ref(key), wait)? else {
        return Err("the hub's list of clients is not a list".into());
    };
    let mut out = vec![];
    for id in ids {
        let id = id.s().to_string();
        let name = hub
            .call("samp.hub.getMetadata", &[key.clone(), Val::text(&id)], wait)
            .ok()
            .and_then(|m| m.get("samp.name").map(|n| n.s().to_string()))
            .unwrap_or_default();
        let subscriptions = match hub.call("samp.hub.getSubscriptions", &[key.clone(), Val::text(&id)], wait) {
            Ok(Val::Map(m)) => m.into_keys().collect(),
            _ => vec![],
        };
        out.push(Client { id, name: name.chars().filter(|c| !c.is_control()).collect(), subscriptions });
    }
    Ok(out)
}

pub fn run(o: &Options, _verbose: bool) -> Result<ExitCode, String> {
    // What goes out is decided before anything is opened.
    let (mtype, params, what): (&str, Val, Option<PathBuf>) = match &o.what {
        What::Clients => ("", Val::Map(BTreeMap::new()), None),
        What::Table { file } | What::Image { file } => {
            let table = matches!(o.what, What::Table { .. });
            let path = std::fs::canonicalize(file).map_err(|e| format!("{}: {e}", file.display()))?;
            let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", file.display()))?;
            if !meta.is_file() || meta.len() == 0 {
                return Err(format!("{}: not a file with content", file.display()));
            }
            let mut head = [0u8; 512];
            let n = std::fs::File::open(&path)
                .and_then(|mut f| f.read(&mut head))
                .map_err(|e| format!("{}: {e}", file.display()))?;
            let head = &head[..n];
            if table
                && !String::from_utf8_lossy(head).contains("<VOTABLE")
                && !String::from_utf8_lossy(head).contains("<?xml")
            {
                return Err(format!("{}: this is not a VOTable (it does not begin as XML)", file.display()));
            }
            if !table && !head.starts_with(b"SIMPLE  =") {
                return Err(format!("{}: this is not a FITS image (it does not begin with SIMPLE)", file.display()));
            }
            let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            let url = file_url(&path)?;
            if table {
                (
                    "table.load.votable",
                    Val::map([
                        ("url", Val::Str(url)),
                        ("table-id", Val::Str(format!("astrocrab-{name}"))),
                        ("name", Val::Str(name)),
                    ]),
                    Some(path),
                )
            } else {
                (
                    "image.load.fits",
                    Val::map([
                        ("url", Val::Str(url)),
                        ("image-id", Val::Str(format!("astrocrab-{name}"))),
                        ("name", Val::Str(name)),
                    ]),
                    Some(path),
                )
            }
        }
        What::Point { ra, dec } => {
            if !ra.is_finite() || !(0.0..360.0).contains(ra) || !dec.is_finite() || !(-90.0..=90.0).contains(dec) {
                return Err(
                    "the position is not on the sky: RA from 0 to 360 and Dec from -90 to 90, in degrees".into()
                );
            }
            (
                "coord.pointAt.sky",
                Val::map([("ra", Val::Str(format!("{ra}"))), ("dec", Val::Str(format!("{dec}")))]),
                None,
            )
        }
    };
    let lock_file = lock_path(o)?;
    let text = std::fs::read_to_string(&lock_file).map_err(|e| {
        format!(
            "{}: {e}: there is no SAMP hub running (start TOPCAT, Aladin or another application that has one)",
            lock_file.display()
        )
    })?;
    let lock = parse_lock(&text)?;
    let hub = Hub { host: lock.host, port: lock.port, path: lock.path, timeout: Duration::from_secs(10) };
    let registered = hub.call("samp.hub.register", &[Val::Str(lock.secret)], hub.timeout)?;
    let key = registered.get("samp.private-key").cloned().ok_or("the hub did not give a private key")?;
    let result = (|| -> Result<(Vec<Client>, Vec<Value>), String> {
        hub.call(
            "samp.hub.declareMetadata",
            &[
                key.clone(),
                Val::map([
                    ("samp.name", Val::text("astrocrab")),
                    ("samp.description.text", Val::text("Astrocrab: is this object already catalogued?")),
                    ("astrocrab.version", Val::text(env!("CARGO_PKG_VERSION"))),
                ]),
            ],
            hub.timeout,
        )?;
        let all = clients(&hub, &key)?;
        if mtype.is_empty() {
            return Ok((all, vec![]));
        }
        let wanted: Vec<&Client> = all
            .iter()
            .filter(|c| c.subscriptions.iter().any(|s| subscribed(s, mtype)))
            .filter(|c| o.to.is_empty() || o.to.iter().any(|n| n.eq_ignore_ascii_case(&c.name)))
            .collect();
        let mut sent = vec![];
        for c in wanted {
            let message = Val::map([("samp.mtype", Val::text(mtype)), ("samp.params", params.clone())]);
            let reply = hub.call(
                "samp.hub.callAndWait",
                &[key.clone(), Val::text(&c.id), message, Val::Str(o.timeout.to_string())],
                Duration::from_secs(u64::from(o.timeout) + 5),
            );
            let entry = match reply {
                Ok(r) => {
                    let status = r.get("samp.status").map_or("", Val::s).to_string();
                    let error = r
                        .get("samp.error")
                        .and_then(|e| e.get("samp.errortxt"))
                        .map(|e| e.s().chars().filter(|c| !c.is_control()).collect::<String>());
                    json!({"id": c.id, "name": c.name, "status": if status == "samp.ok" { "ok" } else { "error" }, "samp_status": status, "error": error})
                }
                // No answer is not "it did nothing": Aladin 12.060 loads the image of `image.load.fits` and never answers it (an
                // independent client gets the same silence), while answering the table, the position and `samp.app.ping`.
                Err(e) => json!({"id": c.id, "name": c.name, "status": "no_reply",
                    "error": format!("{e}; the program may still have done it: look at it")}),
            };
            sent.push(entry);
        }
        Ok((all, sent))
    })();
    // Whatever happened, leave the hub clean.
    let _ = hub.call("samp.hub.unregister", &[key], hub.timeout);
    let (all, sent) = result?;
    let listeners: Vec<&Client> =
        all.iter().filter(|c| mtype.is_empty() || c.subscriptions.iter().any(|s| subscribed(s, mtype))).collect();
    let doc = json!({
        "schema": SCHEMA, "version": 1, "command": if mtype.is_empty() { "clients" } else { mtype },
        "hub": {"lockfile": lock_file.display().to_string(), "host": hub.host, "port": hub.port},
        "file": what.as_ref().map(|p| p.display().to_string()), "params": if mtype.is_empty() { Value::Null } else { params_json(&params) },
        "clients": all.iter().map(|c| json!({"id": c.id, "name": c.name, "subscriptions": c.subscriptions})).collect::<Vec<_>>(),
        "recipients": sent,
        "note": "a reply of samp.ok means the application accepted the message; it does not say what it did with the data",
    });
    if o.json {
        println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
    } else if mtype.is_empty() {
        if all.is_empty() {
            println!("The hub has no other application connected.");
        }
        for c in &all {
            println!(
                "{:<8} {:<24} listens to: {}",
                c.id,
                c.name,
                if c.subscriptions.is_empty() { "nothing".into() } else { c.subscriptions.join(", ") }
            );
        }
    } else {
        for s in &sent {
            println!(
                "{:<8} {:<24} {}{}",
                s["id"].as_str().unwrap_or(""),
                s["name"].as_str().unwrap_or(""),
                s["status"].as_str().unwrap_or(""),
                s["error"].as_str().map_or(String::new(), |e| format!(": {e}"))
            );
        }
        if sent.is_empty() {
            println!(
                "No connected application listens to {mtype}{}.",
                if o.to.is_empty() { String::new() } else { format!(" under the name {}", o.to.join(" or ")) }
            );
        }
    }
    if mtype.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let _ = listeners;
    Ok(if sent.is_empty() {
        ExitCode::from(3)
    } else if sent.iter().all(|s| s["status"] == "ok") {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    })
}

fn params_json(v: &Val) -> Value {
    match v {
        Val::Str(s) => json!(s),
        Val::List(l) => Value::Array(l.iter().map(params_json).collect()),
        Val::Map(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), params_json(v))).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_built_and_a_response_is_read() {
        let x = call_xml("samp.hub.notify", &[Val::text("k<&>"), Val::map([("a", Val::List(vec![Val::text("1")]))])]);
        assert!(x.contains("<methodName>samp.hub.notify</methodName>") && x.contains("k&lt;&amp;&gt;"));
        let r = parse_response("<?xml version='1.0'?><methodResponse><params><param><value><struct><member><name>samp.private-key</name><value><string>pk_1</string></value></member><member><name>n</name><value><int>3</int></value></member></struct></value></param></params></methodResponse>").unwrap();
        assert_eq!(r.get("samp.private-key").unwrap().s(), "pk_1");
        assert_eq!(r.get("n").unwrap().s(), "3");
        let f = parse_response(
            "<methodResponse><fault><value><struct><member><name>faultCode</name><value><int>1</int></value></member><member><name>faultString</name><value><string>bad key</string></value></member></struct></value></fault></methodResponse>",
        );
        assert!(f.unwrap_err().contains("bad key"));
        assert!(parse_response("<!DOCTYPE x [<!ENTITY a 'b'>]><methodResponse/>").is_err());
    }

    #[test]
    fn the_lockfile_must_be_a_hub_here() {
        let lock = |url: &str| {
            format!("# SAMP lockfile\nsamp.secret=abc\nsamp.hub.xmlrpc.url={url}\nsamp.profile.version=1.3\n")
        };
        let l = parse_lock(&lock("http://127.0.0.1:2345/xmlrpc")).unwrap();
        assert_eq!((l.host.as_str(), l.port, l.path.as_str()), ("127.0.0.1", 2345, "/xmlrpc"));
        assert!(parse_lock(&lock("http://localhost:1/")).is_ok());
        assert!(parse_lock(&lock("http://[::1]:5/x")).is_ok());
        assert!(parse_lock(&lock("http://example.org:2345/xmlrpc")).unwrap_err().contains("not this computer"));
        assert!(parse_lock(&lock("https://127.0.0.1:2345/")).unwrap_err().contains("plain http"));
        assert!(parse_lock("samp.hub.xmlrpc.url=http://127.0.0.1:1/").unwrap_err().contains("samp.secret"));
    }

    #[test]
    fn file_addresses_keep_spaces_and_symbols() {
        // an absolute local path of the platform: `/home/..` on unix, `C:/home/..` on Windows
        let (path, want) = if cfg!(windows) {
            ("C:/home/a b/c#d%e?f/ñ.vot", "file:///C:/home/a%20b/c%23d%25e%3Ff/%C3%B1.vot")
        } else {
            ("/home/a b/c#d%e?f/ñ.vot", "file:///home/a%20b/c%23d%25e%3Ff/%C3%B1.vot")
        };
        assert_eq!(file_url(Path::new(path)).unwrap(), want);
        assert_eq!(percent_decode("a%20b"), "a b");
        assert!(file_url(Path::new("relative.vot")).is_err());
    }

    #[test]
    fn windows_paths_become_whole_file_urls() {
        let want = "file:///C:/Users/a%20b/c%23d%25e/%C3%B1.vot";
        assert_eq!(windows_file_url(r"C:\Users\a b\c#d%e\ñ.vot").unwrap(), want);
        assert_eq!(windows_file_url(r"\\?\C:\Users\a b\c#d%e\ñ.vot").unwrap(), want);
        assert_eq!(windows_file_url("c:/Users/a b/c#d%e/ñ.vot").unwrap(), want.replace("C:", "c:"));
        for bad in
            [r"\\server\share\f.vot", r"\\?\UNC\server\share\f.vot", r"C:f.vot", r"relative\f.vot", "/home/a", "C:", ""]
        {
            assert!(windows_file_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn subscriptions_have_patterns() {
        assert!(subscribed("table.load.votable", "table.load.votable"));
        assert!(subscribed("table.*", "table.load.votable") && subscribed("*", "image.load.fits"));
        assert!(!subscribed("table.*", "tablet.load") && !subscribed("image.load.fits", "table.load.votable"));
    }
}
