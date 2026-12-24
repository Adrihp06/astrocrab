//! From a name to a position: local copies first, then Sesame (SIMBAD, NED, VizieR) and NED.
use crate::engine::Engine;
use crate::geo::Position;
use crate::local;
use crate::model::{Error, clean};
use crate::net::check_status;
use reqwest::Url;

const SESAME: [&str; 3] = [
    "https://vizier.cfa.harvard.edu/viz-bin/nph-sesame/-oI/SNV",
    "https://vizier.idia.ac.za/viz-bin/nph-sesame/-oI/SNV",
    "https://cds.unistra.fr/cgi-bin/nph-sesame/-oI/SNV",
];
const NED: &str = "https://ned.ipac.caltech.edu/srs/ObjectLookup";

#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub name: String,
    pub pos: Position,
    pub by: String,
}

/// `Ok(None)`: it answered and does not know the name.
pub fn read_sesame(body: &str) -> Result<Option<Resolved>, Error> {
    let bad = |m: &str| Error::Contract(format!("Sesame: {m}"));
    if !body.trim_start().starts_with('#') || !body.contains("#====Done") {
        return Err(bad("unexpected or cut answer"));
    }
    let find = |p: &str| body.lines().find_map(|l| l.strip_prefix(p));
    let Some(j) = find("%J ") else {
        return Ok(None);
    };
    let mut n = j.split_whitespace().map(str::parse::<f64>);
    let (Some(Ok(ra)), Some(Ok(dec))) = (n.next(), n.next()) else {
        return Err(bad("unreadable position"));
    };
    let name = find("%I.0 ").unwrap_or("").to_string();
    Ok(Some(Resolved { name: clean(&name), pos: Position::new(ra, dec).map_err(|m| bad(&m))?, by: "Sesame".into() }))
}

pub fn read_ned(body: &str) -> Result<Option<Resolved>, Error> {
    let bad = |m: &str| Error::Contract(format!("NED: {m}"));
    let v: serde_json::Value = serde_json::from_str(body).map_err(|_| bad("not JSON"))?;
    match v["ResultCode"].as_i64() {
        Some(3) => {}
        Some(_) => return Ok(None),
        None => return Err(bad("missing ResultCode")),
    }
    let p = &v["Preferred"];
    let (Some(ra), Some(dec)) = (p["Position"]["RA"].as_f64(), p["Position"]["Dec"].as_f64()) else {
        return Err(bad("missing position"));
    };
    let name = clean(p["Name"].as_str().unwrap_or(""));
    Ok(Some(Resolved { name, pos: Position::new(ra, dec).map_err(|m| bad(&m))?, by: "NED".into() }))
}

impl Engine {
    pub async fn resolve(&self, name: &str) -> Result<Resolved, String> {
        let name = name.trim();
        if name.is_empty() || name.len() > 100 || name.chars().any(char::is_control) {
            return Err("invalid name".into());
        }
        if let Some(r) = self.with_db(|d| local::by_name(d, name)) {
            return Ok(Resolved { name: clean(&r.name), pos: r.pos, by: "local copy".into() });
        }
        let mut failures = vec![];
        let mut answered = false;
        for base in SESAME {
            let r = async {
                let mut u = Url::parse(base).map_err(|e| Error::Contract(e.to_string()))?;
                u.set_query(Some(&url_encode(name)));
                let a = self.net.get(u, 200_000, 30, false).await?;
                check_status(&a)?;
                read_sesame(a.text()?)
            };
            match r.await {
                Ok(Some(r)) => return Ok(r),
                Ok(None) => {
                    answered = true;
                    break;
                }
                Err(e) => failures.push(e.to_string()),
            }
        }
        let r = async {
            let mut u = Url::parse(NED).map_err(|e| Error::Contract(e.to_string()))?;
            u.query_pairs_mut().append_pair("name", name);
            let a = self.net.get(u, 200_000, 30, false).await?;
            check_status(&a)?;
            read_ned(a.text()?)
        };
        match r.await {
            Ok(Some(r)) => Ok(r),
            Ok(None) if answered => Err(format!("no name service knows {name:?}")),
            Ok(None) => Err(format!("NED does not know {name:?} and Sesame did not answer: {}", failures.join("; "))),
            Err(e) => {
                failures.push(e.to_string());
                Err(format!("could not look up the name: {}", failures.join("; ")))
            }
        }
    }
}

fn url_encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
