//! The stages of `unknown`, without network: made-up skies, and recorded answers with a supernova taken out.
use astrocrab::engine::{Coverage, Engine, Question};
use astrocrab::geo::{Observatory, Position};
use astrocrab::model::{Error, Kind, Report, Row, Verdict, decide};
use astrocrab::sources::{Source, load};
use astrocrab::table::{Detection, Unusable};
use astrocrab::unknown::{Archives, Group, Settled, Summary, Writer, expected, run};
use chrono::{DateTime, Utc};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Source, and the positions it was asked about together
type Call = (String, Vec<Position>);
type Rows = dyn Fn(&Source, Question, usize) -> Result<Vec<Row>, Error> + Send + Sync;

/// Archives that answer what `rows` says: for a source, a question, and how many questions came with it.
#[derive(Clone)]
struct Fake {
    engine: Arc<Engine>,
    rows: Arc<Rows>,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl Fake {
    fn new(rows: impl Fn(&Source, Question, usize) -> Result<Vec<Row>, Error> + Send + Sync + 'static) -> Self {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        astrocrab::store::prepare(&db).unwrap();
        let engine = Arc::new(Engine::with(db, true).unwrap());
        Self { engine, rows: Arc::new(rows), calls: Arc::default() }
    }
    /// Whether this source was asked about this position.
    fn asked(&self, source: &str, p: Position) -> bool {
        self.calls.lock().unwrap().iter().any(|(s, v)| s == source && v.contains(&p))
    }
}

impl Archives for Fake {
    async fn look(&self, sources: Vec<Source>, qs: Vec<Question>) -> Vec<Vec<Report>> {
        let mut out = vec![vec![]; qs.len()];
        for f in &sources {
            self.calls.lock().unwrap().push((f.id.clone(), qs.iter().map(|q| q.pos).collect()));
            for (q, out) in qs.iter().zip(&mut out) {
                let rows = (self.rows)(f, *q, qs.len());
                out.push(self.engine.report(f, *q, Instant::now(), Some(rows), &[]).await);
            }
        }
        out
    }
    async fn coverage(&self, _: &[Source], _: &[Question]) -> Coverage {
        Coverage::default()
    }
}

fn date() -> DateTime<Utc> {
    "2024-02-01T09:28:15Z".parse().unwrap()
}
fn detection(row: usize, ra: f64, dec: f64) -> Detection {
    let pos = Position { ra, dec };
    Detection { row, name: format!("d{row}"), x: None, y: None, pos, error: 0.3, flags: vec![] }
}
fn go(a: &Fake, v: Vec<Detection>) -> (Vec<Settled>, Summary) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut all = vec![];
    let sources = load().unwrap();
    let keep = |s: &Settled| {
        let detection = s.detection.clone();
        let outcome = decide(detection.pos, 0.3, String::new(), s.outcome.sources.clone(), None);
        all.push(Settled { detection, group: s.group, outcome });
        Ok(())
    };
    let summary = rt.block_on(run(a, &sources, v, date(), Observatory::EARTH_CENTRE, keep)).unwrap();
    all.sort_by_key(|s| s.detection.row);
    (all, summary)
}
fn groups(v: &[Settled]) -> Vec<Group> {
    v.iter().map(|s| s.group).collect()
}
fn at(f: &Source, p: Position, arcsec: f64) -> Row {
    let row = Row::new("x".into(), Position { ra: p.ra, dec: p.dec + arcsec / 3600.0 });
    let kind = f.default_kind.or(f.classes.keys().next().copied()).unwrap_or(Kind::Unknown);
    Row { kind, reliable: f.reliable && !matches!(kind, Kind::Other | Kind::Unknown), ..row }
}
fn down<T>() -> Result<T, Error> {
    Err(Error::Outage("down".into()))
}
/// A field of 0.8 degrees a side.
fn field(n: usize) -> Vec<Detection> {
    let side = (n as f64).sqrt().ceil() as usize;
    let step = 0.8 / side as f64;
    (0..n).map(|i| detection(i + 1, 10.0 + (i % side) as f64 * step, 5.0 + (i / side) as f64 * step)).collect()
}

#[test]
fn each_detection_ends_in_one_group() {
    // By rows: 1 a variable star, 2 only in Pan-STARRS, 3 marginal, 4 nothing, 5 only in ZTF.
    let a = Fake::new(|f, q, _| {
        let n = ((q.pos.ra - 10.0) * 100.0).round() as usize;
        Ok(match (f.id.as_str(), n) {
            ("vsx", 1) => vec![at(f, q.pos, 0.1)],
            ("panstarrs", 2) | ("ztf", 5) => vec![at(f, q.pos, 0.1)],
            ("panstarrs", 3) => vec![at(f, q.pos, 1.3)],
            _ => vec![],
        })
    });
    let v: Vec<_> = (1..=5).map(|i| detection(i, 10.0 + i as f64 / 100.0, 5.0)).collect();
    let (all, s) = go(&a, v.clone());
    let wanted = [Group::Explained, Group::OnlyListed, Group::Doubtful, Group::NobodyHasIt, Group::OnlyListed];
    assert_eq!(groups(&all), wanted);
    assert_eq!((s.total(), s.count(Group::OnlyListed), s.explained_as[&Kind::Variable]), (5, 2, 1));
    // The slow ones, only for what was still open.
    let slow: Vec<bool> = v.iter().map(|d| a.asked("ztf", d.pos)).collect();
    assert_eq!(slow, [false, false, true, true, true]);
    let everybody: Vec<String> = load().unwrap().into_iter().map(|f| f.id).collect();
    let answered: Vec<String> = all[3].outcome.sources.iter().map(|r| r.source.clone()).collect();
    assert_eq!(answered, everybody, "what nobody has was asked to all, and is told in the usual order");
}

#[test]
fn a_failure_in_any_stage_is_never_nobody_has_it() {
    let essential = |id: &'static str| {
        let a = Fake::new(move |f, _, _| {
            if f.id == id || (id == "gaia" && f.id == "gaia_vizier") || (id == "skybot" && f.id == "jpl") {
                down()
            } else {
                Ok(vec![])
            }
        });
        let (all, s) = go(&a, field(30));
        assert!(all.iter().all(|x| x.group == Group::CouldNotBeKnown), "{id}");
        assert_eq!((s.count(Group::NobodyHasIt), s.essential_unanswered[id][&Group::CouldNotBeKnown]), (0, 30));
    };
    // The first two are asked for the whole image, and the other two by tiles.
    for id in ["simbad", "skybot", "ned", "gaia"] {
        essential(id);
    }
    // The last stage has none that is essential: the verdict is that of `look`, and the failure is told.
    let a = Fake::new(|f, _, _| if f.id == "ztf" { down() } else { Ok(vec![]) });
    let (all, s) = go(&a, field(3));
    assert_eq!((groups(&all), s.nobody_has_it_unheard["ztf"]), (vec![Group::NobodyHasIt; 3], 3));
    assert!(written(false, &all, &s).contains("did not answer: ztf"));
    assert!(all.iter().all(|s| s.unheard() == ["ztf"]));
}

#[test]
fn what_fails_for_the_whole_image_is_tried_by_parts() {
    let a = Fake::new(|f, _, together| if f.id == "simbad" && together > 100 { down() } else { Ok(vec![]) });
    let (all, _) = go(&a, field(400));
    assert!(all.iter().all(|x| x.group == Group::NobodyHasIt));
    // It comes back later, for the ones that nobody explained: whether it is essential or not.
    for id in ["ned", "ztf"] {
        let failures = std::sync::atomic::AtomicUsize::new(0);
        let a = Fake::new(move |f, q, _| {
            let first = f.id == id && failures.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 30;
            if first {
                down()
            } else {
                Ok(if f.id == id && q.pos.ra > 10.3 { vec![at(f, q.pos, 0.1)] } else { vec![] })
            }
        });
        let (all, s) = go(&a, field(30));
        assert_eq!((s.count(Group::CouldNotBeKnown), s.nobody_has_it_unheard.len(), s.total()), (0, 0, 30), "{id}");
        assert!(all.iter().all(|x| (x.group == Group::NobodyHasIt) == (x.detection.pos.ra <= 10.3)), "{id}");
    }
    // JPL answered for SkyBoT: there is no need to insist.
    let a = Fake::new(|f, _, _| if f.id == "skybot" { down() } else { Ok(vec![]) });
    go(&a, field(400));
    assert_eq!(a.calls.lock().unwrap().iter().filter(|c| c.0 == "skybot").count(), 1);
}

/// The same detections, asked to everybody at once as `batch` does, against the stages. Whatever fails, what is shown
/// is the same.
#[test]
fn the_stages_hide_nothing() {
    for seed in 0..6u64 {
        let any = move |f: &Source, p: Position, n: u64| {
            let mut h = seed ^ p.ra.to_bits().rotate_left(17) ^ p.dec.to_bits() ^ n;
            for b in f.id.bytes() {
                h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3).rotate_left(23);
            }
            (h.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40) as f64 / (1u64 << 24) as f64
        };
        let rows = move |f: &Source, q: Question, _: usize| {
            // Some sources fail in some seeds, always.
            if any(f, Position { ra: 0.0, dec: 0.0 }, 1) < 0.08 * seed as f64 {
                return down();
            }
            Ok(if any(f, q.pos, 2) < 0.03 { vec![at(f, q.pos, any(f, q.pos, 3) * 2.0)] } else { vec![] })
        };
        let a = Fake::new(rows);
        let v = field(200);
        let (all, s) = go(&a, v.clone());
        assert_eq!(s.total(), 200);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let q = |d: &Detection| Question {
            pos: d.pos,
            error: d.error,
            date: date(),
            observatory: Observatory::EARTH_CENTRE,
        };
        let whole = rt.block_on(a.look(load().unwrap(), v.iter().map(q).collect()));
        let mut kept = 0;
        for (d, (staged, reports)) in v.iter().zip(all.iter().zip(whole)) {
            let once = Group::of(decide(d.pos, d.error, String::new(), reports, None).verdict);
            if staged.group.shown() || once.shown() {
                kept += 1;
                assert_eq!(staged.group, once, "seed {seed}, row {}", d.row);
            }
        }
        assert!(kept > 20, "seed {seed}: {kept}");
    }
}

#[test]
fn thousands_of_detections_are_few_questions() {
    let a = Fake::new(|f, q, _| Ok(if f.id == "gcvs" && q.pos.ra > 10.01 { vec![at(f, q.pos, 0.0)] } else { vec![] }));
    let v = field(3000);
    let qs: Vec<_> = v
        .iter()
        .map(|d| Question { pos: d.pos, error: 0.3, date: date(), observatory: Observatory::EARTH_CENTRE })
        .collect();
    let (all, s) = go(&a, v);
    let rows: Vec<usize> = all.iter().map(|x| x.detection.row).collect();
    assert_eq!((rows, s.total()), ((1..=3000).collect(), 3000), "all of them, once");
    let calls = a.calls.lock().unwrap();
    let times = |id: &str| calls.iter().filter(|c| c.0 == id).count();
    assert_eq!((times("simbad"), times("skybot")), (1, 1), "the whole image");
    assert!((16..=36).contains(&times("ned")), "{}", times("ned"));
    let (least, most) = expected(&load().unwrap(), &qs);
    assert!(least < 300 && most > 3000, "{least} {most}");
}

#[test]
fn repeated_names_and_no_detections() {
    let a = Fake::new(|_, _, _| Ok(vec![]));
    let mut v = field(4);
    v.iter_mut().for_each(|d| d.name = "same".into());
    assert_eq!(go(&a, v).0.iter().map(|s| s.detection.row).collect::<Vec<_>>(), [1, 2, 3, 4]);
    let (all, s) = go(&Fake::new(|_, _, _| panic!("nothing to ask")), vec![]);
    assert!(all.is_empty() && s.total() == 0);
}

fn written(json: bool, v: &[Settled], s: &Summary) -> String {
    let mut w = Writer { out: vec![], json };
    let lost = [Unusable { row: 9, name: "lost".into(), reason: "it has no position".into() }];
    w.header(v.len(), &lost, date(), Observatory::EARTH_CENTRE, (1, 2)).unwrap();
    v.iter().for_each(|x| w.settled(x).unwrap());
    w.summary(s, &lost, 7).unwrap();
    String::from_utf8(w.out).unwrap()
}

#[test]
fn the_output_adds_up_and_warns() {
    let a = Fake::new(|f, q, _| match (f.id.as_str(), q.pos.ra > 10.3) {
        ("vsx", false) => Ok(vec![at(f, q.pos, 0.1)]),
        ("simbad", _) if q.pos.dec > 5.3 => down(),
        _ => Ok(vec![]),
    });
    let mut v = field(4);
    v[1].flags = vec!["saturated".into()];
    let (all, s) = go(&a, v);
    assert_eq!(groups(&all), [Group::Explained, Group::NobodyHasIt, Group::Explained, Group::CouldNotBeKnown]);
    let lines: Vec<serde_json::Value> =
        written(true, &all, &s).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 6);
    assert!(lines.iter().all(|l| l["schema"] == "astrocrab.unknown" && l["version"] == 1));
    assert_eq!((&lines[0]["type"], &lines[0]["not_asked"][0]["row"]), (&"header".into(), &9.into()));
    assert!(lines[1].get("outcome").is_none() && lines[1]["kind"] == "variable");
    assert_eq!((&lines[2]["group"], &lines[2]["flags"][0]), (&"nobody_has_it".into(), &"saturated".into()));
    assert_eq!(lines[4]["outcome"]["verdict"], "inconclusive");
    let sum: u64 = lines[5]["groups"].as_object().unwrap().values().map(|n| n.as_u64().unwrap()).sum();
    assert_eq!((sum, &lines[5]["detections"], &lines[5]["groups"]["doubtful"]), (4, &4.into(), &0.into()));
    let text = written(false, &all, &s);
    assert!(text.contains("NOBODY HAS IT") && text.contains("flags: saturated") && !text.contains(" d1 "));
    assert!(text.contains("COULD NOT BE KNOWN") && text.contains("No answer from simbad"));
    assert!(text.contains("not a discovery") && text.contains("Not asked: 1 rows"));
}

#[test]
fn it_stops_if_nobody_reads() {
    let a = Fake::new(|_, _, _| Ok(vec![]));
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let sources = load().unwrap();
    let r = rt.block_on(run(&a, &sources, field(400), date(), Observatory::EARTH_CENTRE, |_| Err("gone".into())));
    assert_eq!(r.unwrap_err(), "gone");
}

/// What each archive answered around SN 2024ana on 2026-12-25, as it came. ESA's Gaia was down.
fn recorded() -> std::collections::HashMap<String, String> {
    let file = std::fs::File::open(format!("{}/tests/samples/sn2024ana.zip", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut z = zip::ZipArchive::new(file).unwrap();
    let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
    let mut read = |n: &str| std::io::read_to_string(z.by_name(n).unwrap()).unwrap();
    names.iter().map(|n| (n.split('.').next().unwrap().to_string(), read(n))).collect()
}

#[test]
fn a_supernova_taken_out_of_the_answers_is_something_nobody_has() {
    use astrocrab::sources::Protocol;
    // As SExtractor measured them in the image of ZTF: the supernova, and the nucleus of its galaxy.
    let (sn, nucleus) = (detection(40, 194.5941053, 27.9661664), detection(19, 194.5909957, 27.9677293));
    let ask = |hidden: bool| {
        let all = recorded();
        let a = Fake::new(move |f, q, _| {
            let Some(body) = all.get(&f.id) else {
                return if f.id == "exoplanets" { Ok(vec![]) } else { down() };
            };
            let mut rows = match f.protocol {
                Protocol::Tns => {
                    let v: serde_json::Value = serde_json::from_str(body).unwrap();
                    let one = |m: &serde_json::Value| {
                        let place = |k: &str| m["position"][k].as_f64().unwrap();
                        let pos = Position { ra: place("ra"), dec: place("dec") };
                        let class = m["class"].as_str().map(str::to_string);
                        Row { class, kind: Kind::Supernova, reliable: true, ..Row::new(m["name"].to_string(), pos) }
                    };
                    v["sources"]["tns"]["matches"].as_array().unwrap().iter().map(one).collect()
                }
                Protocol::Skybot => astrocrab::skybot::read(body)?,
                Protocol::Jpl => astrocrab::skybot::jpl::read(body)?,
                p => astrocrab::engine::interpret(f, &astrocrab::votable::read(body, p == Protocol::Tap)?)?,
            };
            rows.retain(|r| q.pos.separation(&r.pos) <= f.radius);
            if hidden {
                rows.retain(|r| r.pos.separation(&Position { ra: 194.594077, dec: 27.966151 }) > 1.5);
            }
            Ok(rows)
        });
        go(&a, vec![nucleus.clone(), sn.clone()]).0
    };
    let known = ask(false);
    assert_eq!((known[1].group, known[1].kind()), (Group::Explained, Some(Kind::Supernova)));
    let hidden = ask(true);
    assert_eq!(groups(&hidden), [Group::Explained, Group::NobodyHasIt], "{}", hidden[1].outcome.reason);
    let host = &hidden[1].outcome.possible_hosts[0];
    assert!((host.separation_arcsec - 11.0).abs() < 1.0, "its galaxy is named, and explains nothing: {host:?}");
}

#[test]
fn what_waits_for_the_end_can_change_no_explanation() {
    let waits: Vec<_> = load().unwrap().into_iter().filter(|f| f.one_by_one || f.heavy).collect();
    assert_eq!(waits.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["ztf", "euclid", "legacy"]);
    assert!(waits.iter().all(|f| f.essential.is_none() && !f.identifies()));
}

#[test]
fn the_groups_are_the_verdicts() {
    let shown = [Verdict::Identified, Verdict::Listed, Verdict::Uncertain, Verdict::NotFound, Verdict::Inconclusive]
        .map(|v| Group::of(v).shown());
    assert_eq!(shown, [false, false, false, true, true]);
}
