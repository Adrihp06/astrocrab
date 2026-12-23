//! HTTP with limits. The registry holds third-party addresses, so private networks are never reached.
use crate::model::Error;
use chrono::{DateTime, TimeDelta, Utc};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, StatusCode, Url, redirect};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Semaphore;

/// Large archives take several requests at a time; small ones, two.
pub fn per_host(host: &str) -> usize {
    match host {
        h if h.starts_with("vizier") => 6,
        "heasarc.gsfc.nasa.gov" | "irsa.ipac.caltech.edu" => 4,
        _ => 2,
    }
}

pub struct Net {
    client: Client,
    total: Semaphore,
    hosts: Mutex<HashMap<String, Arc<Semaphore>>>,
    /// Hosts that are failing, with how many times in a row and when the last one was.
    down: Mutex<HashMap<String, Failing>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failing {
    pub times: u32,
    pub last: DateTime<Utc>,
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
}

pub struct Answer {
    pub status: StatusCode,
    pub body: Vec<u8>,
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
        Ok(Self { client, total: Semaphore::new(32), hosts: Mutex::default(), down: Mutex::default() })
    }

    /// With `has_mirror`, a host that already failed is not tried again: the mirror goes next,
    /// even if the failure came while this request was queueing.
    pub async fn get(&self, url: Url, max: usize, seconds: u64, has_mirror: bool) -> Result<Answer, Error> {
        if !acceptable(&url) {
            return Err(Error::Contract("address not allowed".into()));
        }
        let host = url.host_str().unwrap_or("").to_string();
        let turn =
            lock(&self.hosts).entry(host.clone()).or_insert_with(|| Arc::new(Semaphore::new(per_host(&host)))).clone();
        let outage = |m: String| Error::Outage(format!("{host}: {m}"));
        let _one = turn.acquire().await.map_err(|e| outage(e.to_string()))?;
        let _two = self.total.acquire().await.map_err(|e| outage(e.to_string()))?;
        if has_mirror && self.is_down(&host) {
            return Err(outage("it had already failed in this run".into()));
        }
        let work = async {
            let mut r = self.client.get(url).send().await.map_err(|e| outage(cause(&e)))?;
            let status = r.status();
            let mut body = vec![];
            while let Some(t) = r.chunk().await.map_err(|e| outage(cause(&e)))? {
                if body.len() + t.len() > max {
                    return Err(Error::Truncated(format!("{host}: more than {max} bytes")));
                }
                body.extend_from_slice(&t);
            }
            Ok(Answer { status, body })
        };
        let r = tokio::time::timeout(Duration::from_secs(seconds), work)
            .await
            .unwrap_or_else(|_| Err(outage(format!("no answer in {seconds} s"))));
        let failed = match &r {
            Ok(x) => matches!(check_status(x), Err(Error::Outage(_))),
            Err(e) => matches!(e, Error::Outage(_)),
        };
        let mut down = lock(&self.down);
        if failed {
            let f = down.entry(host).or_insert(Failing { times: 0, last: Utc::now() });
            *f = Failing { times: f.times + 1, last: Utc::now() };
        } else {
            down.remove(&host);
        }
        drop(down);
        r
    }

    pub fn is_down(&self, host: &str) -> bool {
        lock(&self.down).get(host).is_some_and(|f| f.recent(Utc::now()))
    }
    pub fn is_hopeless(&self, host: &str) -> bool {
        lock(&self.down).get(host).is_some_and(|f| f.hopeless(Utc::now()))
    }
    pub fn recall(&self, v: Vec<(String, Failing)>) {
        lock(&self.down).extend(v);
    }
    pub fn failing(&self) -> Vec<(String, Failing)> {
        lock(&self.down).iter().map(|(h, f)| (h.clone(), *f)).collect()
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

/// 400 and the like: they no longer accept our query. 404, 429 and 5xx tend to pass.
pub fn check_status(r: &Answer) -> Result<(), Error> {
    let m = format!("HTTP {}", r.status.as_u16());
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
        let f = |times, minutes| Failing { times, last: now - TimeDelta::minutes(minutes) };
        assert!(f(1, 1).recent(now) && !f(1, 1).hopeless(now) && f(3, 1).hopeless(now));
        assert!(!f(9, 6).hopeless(now), "after five minutes it gets another chance");
        assert!(!f(9, 20).recent(now));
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
