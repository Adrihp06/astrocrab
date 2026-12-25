//! HTTP with limits. The registry holds third-party addresses, so private networks are never reached.
use crate::model::Error;
use crate::trace::{self, Attempt, Page, Problem};
use chrono::{DateTime, TimeDelta, Utc};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, StatusCode, Url, redirect};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Semaphore;

/// Large archives take several requests at a time; small ones, two.
pub fn per_host(host: &str) -> usize {
    match host {
        h if h.starts_with("vizier") => 6,
        // Coverage maps: small and quick.
        "alasky.cds.unistra.fr" => 6,
        // Its rules ask for one at a time.
        "ssd-api.jpl.nasa.gov" => 1,
        "heasarc.gsfc.nasa.gov" | "irsa.ipac.caltech.edu" => 4,
        _ => 2,
    }
}

pub struct Net {
    client: Client,
    total: Semaphore,
    hosts: Mutex<HashMap<String, Arc<Semaphore>>>,
    /// Requests under way or queueing on each host, and how many seconds it takes to answer.
    load: Mutex<HashMap<String, Load>>,
    /// Hosts that are failing, with how many times in a row and when the last one was.
    down: Mutex<HashMap<String, Failing>>,
    /// Requests sent so far
    pub sent: AtomicUsize,
}

#[derive(Debug, Clone, Copy, Default)]
struct Load {
    pending: usize,
    seconds: Option<f64>,
}

/// Seconds until a host would answer one more request. Before knowing it, the first addresses are the best.
fn expected(load: Load, slots: usize, place: usize) -> f64 {
    (load.pending / slots + 1) as f64 * load.seconds.unwrap_or(3.0 * (place + 1) as f64)
}

pub fn host_of(url: &str) -> String {
    Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failing {
    pub times: u32,
    pub last: DateTime<Utc>,
    /// The last thing that went wrong
    pub why: String,
    pub problem: Problem,
}

impl Failing {
    /// Failed a moment ago: if there is a mirror, better start with it.
    pub fn recent(&self, now: DateTime<Utc>) -> bool {
        now - self.last < TimeDelta::minutes(15)
    }
    /// Three in a row: nobody waits for it again until five minutes have passed.
    pub fn hopeless(&self, now: DateTime<Utc>) -> bool {
        self.times >= 3 && now - self.last < TimeDelta::minutes(5)
    }
    /// Never just "it is failing": also how, or the cause stays hidden.
    pub fn describe(&self, now: DateTime<Utc>) -> String {
        let ago = (now - self.last).num_seconds().max(0);
        let ago = if ago < 90 { format!("{ago} s") } else { format!("{} min", ago / 60) };
        let why = if self.why.is_empty() { String::new() } else { format!(": {}", self.why) };
        format!("{} failures in a row, the last one {ago} ago{why}", self.times)
    }
}

/// What is known of a request, even if it is cut short.
#[derive(Clone, Copy, Default)]
struct Seen {
    problem: Option<Problem>,
    code: Option<u16>,
    bytes: u64,
}

pub struct Answer {
    pub status: StatusCode,
    pub body: Vec<u8>,
    pub host: String,
    pub page: Page,
}

impl Answer {
    pub fn text(&self) -> Result<&str, Error> {
        std::str::from_utf8(&self.body).map_err(|_| Error::Contract("the answer is not UTF-8".into()))
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Resolves each name once per run, a few at a time, and only to public addresses.
struct Dns {
    turn: Arc<Semaphore>,
    known: Arc<Mutex<HashMap<String, Vec<SocketAddr>>>>,
}

/// When the resolver of this computer fails. It only learns the name of the server.
async fn ask_public_dns(host: &str) -> Result<Vec<SocketAddr>, String> {
    let down = |_| "the server name could not be resolved".to_string();
    let c = Client::builder()
        .redirect(redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(down)?;
    let mut u = Url::parse("https://1.1.1.1/dns-query").map_err(|e| e.to_string())?;
    u.query_pairs_mut().extend_pairs([("name", host), ("type", "A")]);
    let r = c.get(u).header("accept", "application/dns-json").send().await.map_err(down)?;
    let v: serde_json::Value = serde_json::from_slice(&r.bytes().await.map_err(down)?).map_err(|e| e.to_string())?;
    let found = v["Answer"].as_array().into_iter().flatten().filter_map(|a| a["data"].as_str()?.parse().ok());
    let found: Vec<_> = found.map(|ip: IpAddr| SocketAddr::new(ip, 0)).collect();
    if found.is_empty() { Err("the server name does not exist".into()) } else { Ok(found) }
}

impl Resolve for Dns {
    fn resolve(&self, name: Name) -> Resolving {
        let (turn, known, host) = (self.turn.clone(), self.known.clone(), name.as_str().to_string());
        Box::pin(async move {
            let cached = |k: &Mutex<HashMap<String, Vec<SocketAddr>>>| lock(k).get(&host).cloned();
            if let Some(a) = cached(&known) {
                return Ok(Box::new(a.into_iter()) as Addrs);
            }
            let _turn = turn.acquire_owned().await?;
            if let Some(a) = cached(&known) {
                return Ok(Box::new(a.into_iter()) as Addrs);
            }
            let h = host.clone();
            let found: Vec<SocketAddr> = tokio::task::spawn_blocking(move || {
                // Resolvers fail now and then under load: a second try costs little.
                (h.as_str(), 0).to_socket_addrs().or_else(|_| {
                    std::thread::sleep(Duration::from_secs(1));
                    (h.as_str(), 0).to_socket_addrs()
                })
            })
            .await?
            .map(Iterator::collect)
            .unwrap_or_default();
            let found = if found.is_empty() { ask_public_dns(&host).await? } else { found };
            let public: Vec<_> = found.into_iter().filter(|a| is_public(a.ip())).collect();
            if public.is_empty() {
                return Err("the name does not lead to a public address".into());
            }
            lock(&known).insert(host, public.clone());
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_multicast()
                || a.is_broadcast()
                || a.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 198 && (18..20).contains(&o[1]))
                || o[0] >= 240)
        }
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => is_public(IpAddr::V4(v4)),
            // Global unicast only.
            None => a.segments()[0] & 0xe000 == 0x2000,
        },
    }
}

/// Web address with a host name. Literal IPs would skip the resolver above.
pub fn acceptable(u: &Url) -> bool {
    matches!(u.scheme(), "http" | "https")
        && u.username().is_empty()
        && u.password().is_none()
        && u.domain().is_some_and(|d| d.contains('.'))
}

impl Net {
    pub fn new() -> Result<Self, String> {
        let same_host = redirect::Policy::custom(|a| {
            let first = a.previous().first().cloned();
            let same = first.as_ref().and_then(Url::host_str) == a.url().host_str();
            let downgrade = first.is_some_and(|f| f.scheme() == "https") && a.url().scheme() != "https";
            if a.previous().len() > 5 || !same || downgrade {
                a.error("redirected to another server")
            } else {
                a.follow()
            }
        });
        let client = Client::builder()
            .user_agent(concat!("astrocrab/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(25))
            .dns_resolver(Arc::new(Dns { turn: Arc::new(Semaphore::new(6)), known: Arc::default() }))
            .redirect(same_host)
            .no_proxy()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            client,
            total: Semaphore::new(32),
            hosts: Mutex::default(),
            load: Mutex::default(),
            down: Mutex::default(),
            sent: AtomicUsize::new(0),
        })
    }

    /// With `give_up`, it does not insist on a server that turned out to be down while this request queued.
    pub async fn get(&self, url: Url, max: usize, seconds: u64, give_up: bool) -> Result<Answer, Error> {
        if !acceptable(&url) {
            return Err(Error::Contract("address not allowed".into()));
        }
        let host = url.host_str().unwrap_or("").to_string();
        let arrived = std::time::Instant::now();
        let turn =
            lock(&self.hosts).entry(host.clone()).or_insert_with(|| Arc::new(Semaphore::new(per_host(&host)))).clone();
        let outage = |m: String| Error::Outage(format!("{host}: {m}"));
        lock(&self.load).entry(host.clone()).or_default().pending += 1;
        // Counted out however this ends, even if nobody waits for it any more.
        let _pending = Leaving(self, host.clone());
        let _one = turn.acquire().await.map_err(|e| outage(e.to_string()))?;
        let _two = self.total.acquire().await.map_err(|e| outage(e.to_string()))?;
        if let (true, Some(e)) = (give_up, self.left_alone(&host)) {
            return Err(e);
        }
        self.sent.fetch_add(1, Relaxed);
        let queued = arrived.elapsed();
        let start = std::time::Instant::now();
        // What went wrong, by its name: the error that comes out only carries the words.
        let seen = Mutex::new(Seen::default());
        let broken = |e: reqwest::Error| {
            let text = cause(&e);
            lock(&seen).problem = Some(classify(&e, &text));
            outage(text)
        };
        let work = async {
            let mut r = self.client.get(url).send().await.map_err(broken)?;
            let status = r.status();
            lock(&seen).code = Some(status.as_u16());
            let mut body = vec![];
            while let Some(t) = r.chunk().await.map_err(broken)? {
                if body.len() + t.len() > max {
                    lock(&seen).problem = Some(Problem::TooMuch);
                    return Err(Error::Truncated(format!("{host}: more than {max} bytes")));
                }
                body.extend_from_slice(&t);
                lock(&seen).bytes = body.len() as u64;
            }
            Ok(Answer { status, body, host: host.clone(), page: None })
        };
        let mut r = tokio::time::timeout(Duration::from_secs(seconds), work).await.unwrap_or_else(|_| {
            let mut seen = lock(&seen);
            seen.problem = Some(Problem::Timeout);
            let how = if seen.code.is_some() { "the answer did not end" } else { "no answer" };
            Err(outage(format!("{how} in {seconds} s")))
        });
        let bad = match &r {
            Ok(x) => check_status(x).err(),
            Err(e) => Some(e.clone()),
        };
        let why = bad.as_ref().map(|e| e.message().trim_start_matches(&format!("{host}: ")).to_string());
        let failed = matches!(bad, Some(Error::Outage(_)));
        let Seen { problem, code, bytes } = *lock(&seen);
        let problem = problem.or_else(|| Problem::of_status(code?));
        let page = trace::note(Attempt {
            server: host.clone(),
            asked: true,
            problem,
            detail: why.clone(),
            http_status: code,
            bytes,
            started_ms: 0,
            queued_ms: queued.as_millis() as u64,
            ms: start.elapsed().as_millis() as u64,
            shared: false,
        });
        if let Ok(x) = &mut r {
            x.page = page;
        }
        if !failed {
            let now = start.elapsed().as_secs_f64();
            let mut load = lock(&self.load);
            let l = load.entry(host.clone()).or_default();
            l.seconds = Some(l.seconds.map_or(now, |s| s * 0.8 + now * 0.2));
        }
        let mut down = lock(&self.down);
        if failed {
            let times = down.get(&host).map_or(0, |f| f.times) + 1;
            down.insert(
                host,
                Failing {
                    times,
                    last: Utc::now(),
                    why: why.unwrap_or_default(),
                    problem: problem.unwrap_or(Problem::Internal),
                },
            );
        } else {
            down.remove(&host);
        }
        drop(down);
        r
    }

    /// The same addresses, starting with the one that should answer first. Failing ones go last.
    pub fn order<'a, T: AsRef<str>>(&self, urls: &'a [T]) -> Vec<&'a str> {
        let mut v: Vec<_> = urls
            .iter()
            .enumerate()
            .map(|(i, u)| {
                let host = host_of(u.as_ref());
                let load = lock(&self.load).get(&host).copied().unwrap_or_default();
                (self.is_down(&host), expected(load, per_host(&host), i), u.as_ref())
            })
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        v.into_iter().map(|x| x.2).collect()
    }
    pub fn is_down(&self, host: &str) -> bool {
        lock(&self.down).get(host).is_some_and(|f| f.recent(Utc::now()))
    }
    /// Notes and says why a server is not asked now, if that is the case.
    pub fn left_alone(&self, host: &str) -> Option<Error> {
        let now = Utc::now();
        let f = lock(&self.down).get(host).filter(|f| f.hopeless(now)).cloned()?;
        let why = f.describe(now);
        trace::note(Attempt::left_alone(host, f.problem, why.clone()));
        Some(Error::Outage(format!("{host}: left alone for a few minutes after {why}")))
    }
    /// Lets those left alone be asked again now. The first new failure leaves them alone once more.
    pub fn second_chance(&self) {
        lock(&self.down).values_mut().for_each(|f| f.times = f.times.min(2));
    }
    pub fn recall(&self, v: Vec<(String, Failing)>) {
        lock(&self.down).extend(v);
    }
    pub fn failing(&self) -> Vec<(String, Failing)> {
        lock(&self.down).iter().map(|(h, f)| (h.clone(), f.clone())).collect()
    }
}

struct Leaving<'a>(&'a Net, String);
impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        if let Some(l) = lock(&self.0.load).get_mut(&self.1) {
            l.pending -= 1;
        }
    }
}

/// The root cause, without the URL (it carries the position).
fn cause(e: &reqwest::Error) -> String {
    let mut inner: Option<&dyn std::error::Error> = std::error::Error::source(e);
    let mut text = "connection failed".to_string();
    while let Some(s) = inner {
        text = s.to_string();
        inner = s.source();
    }
    text
}

fn classify(e: &reqwest::Error, text: &str) -> Problem {
    let says = |v: &[&str]| v.iter().any(|x| text.to_lowercase().contains(x));
    match e {
        _ if e.is_timeout() => Problem::Timeout,
        _ if e.is_redirect() => Problem::Redirected,
        _ if says(&["server name", "public address"]) => Problem::NameNotFound,
        _ if says(&["certificate", "handshake", "tls"]) => Problem::Insecure,
        _ if e.is_connect() => Problem::Unreachable,
        _ => Problem::ConnectionLost,
    }
}

/// 400 and the like: they no longer accept our query. 404, 429 and 5xx tend to pass.
pub fn check_status(r: &Answer) -> Result<(), Error> {
    let m = format!("{}: HTTP {}", r.host, r.status.as_u16());
    match r.status.as_u16() {
        200 | 204 => Ok(()),
        404 | 408 | 425 | 429 | 500..=599 => Err(Error::Outage(m)),
        _ => Err(Error::Contract(m)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_host_is_left_alone_for_a_while() {
        let now = Utc::now();
        let f = |times, minutes| Failing {
            times,
            last: now - TimeDelta::minutes(minutes),
            why: "HTTP 503".into(),
            problem: Problem::Busy,
        };
        assert!(f(1, 1).recent(now) && !f(1, 1).hopeless(now) && f(3, 1).hopeless(now));
        assert!(!f(9, 6).hopeless(now), "after five minutes it gets another chance");
        assert!(!f(9, 20).recent(now));
        assert_eq!(f(3, 2).describe(now), "3 failures in a row, the last one 2 min ago: HTTP 503");
    }

    #[test]
    fn the_least_busy_mirror_goes_first() {
        let net = Net::new().unwrap();
        let urls = ["https://a.org/x", "https://b.org/x", "https://c.org/x"];
        assert_eq!(net.order(&urls), urls);
        lock(&net.load).insert("a.org".into(), Load { pending: 8, seconds: Some(3.0) });
        assert_eq!(net.order(&urls)[0], urls[1], "five rounds of 3 s against one of 6 s");
        let f = Failing { times: 1, last: Utc::now(), why: String::new(), problem: Problem::Busy };
        net.recall(vec![("b.org".into(), f)]);
        assert_eq!(net.order(&urls), [urls[2], urls[0], urls[1]]);
    }

    #[test]
    fn private_networks_are_out_of_reach() {
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "100.100.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        assert!(is_public("130.79.128.5".parse().unwrap()) && is_public("2001:660::1".parse().unwrap()));
        for u in
            ["http://127.0.0.1/x", "http://[::1]/x", "http://localhost/x", "file:///etc/passwd", "http://u:p@a.org/"]
        {
            assert!(!acceptable(&Url::parse(u).unwrap()), "{u}");
        }
        assert!(acceptable(&Url::parse("http://a.org:8080/x?").unwrap()));
    }
}
