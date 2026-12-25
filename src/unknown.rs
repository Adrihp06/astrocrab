//! What is in an image that nobody explains. The contract is in docs/unknown.md.
//!
//! In stages, so that thousands of detections do not turn into thousands of requests to each archive. A detection that
//! ends up as unexplained has been asked to every source there is.
use crate::engine::{Coverage, Engine, Question, around, groups};
use crate::geo::{Observatory, Position};
use crate::model::{Kind, Outcome, Report, Status, Verdict, clean, decide};
use crate::sources::Source;
use crate::table::{Detection, PLACING, Unusable};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;
use tokio::task::JoinSet;

pub const SCHEMA: &str = "astrocrab.unknown";
pub const VERSION: u32 = 1;

/// Largest circle, in arcseconds, for the sources with many objects in each square degree. A quarter of a square
/// degree of the Milky Way has more stars than any of them gives in one answer.
const TILE_RADIUS: f64 = 600.0;
/// Tiles at a time. Each server still gets only a few requests at once.
const JOBS: usize = 4;

/// Where each detection ends: one group, given by the verdict and by nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// Some source says what it is
    Explained,
    /// It is in catalogues, and nobody says what it is
    OnlyListed,
    /// The sources disagree, or the match is marginal or ambiguous
    Doubtful,
    /// Every essential source answered, and none has it
    NobodyHasIt,
    /// Nothing clear, and an essential source did not answer
    CouldNotBeKnown,
}

impl Group {
    pub const ALL: [Self; 5] =
        [Self::Explained, Self::OnlyListed, Self::Doubtful, Self::NobodyHasIt, Self::CouldNotBeKnown];

    pub fn of(v: Verdict) -> Self {
        match v {
            Verdict::Identified => Self::Explained,
            Verdict::Listed => Self::OnlyListed,
            Verdict::Uncertain => Self::Doubtful,
            Verdict::NotFound => Self::NobodyHasIt,
            Verdict::Inconclusive => Self::CouldNotBeKnown,
        }
    }

    /// Nobody explains it: it is shown whole.
    pub fn shown(self) -> bool {
        matches!(self, Self::NobodyHasIt | Self::CouldNotBeKnown)
    }

    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Explained => ("explained", "some source says what it is"),
            Self::OnlyListed => ("only listed", "it is in catalogues, and nobody says what it is"),
            Self::Doubtful => ("doubtful", "the sources disagree, or the match is marginal or ambiguous"),
            Self::NobodyHasIt => ("nobody has it", "every essential source answered, and none has it"),
            Self::CouldNotBeKnown => ("could not be known", "an essential source did not answer"),
        }
    }
}

/// Who answers. The engine, or recorded answers in the tests.
pub trait Archives: Clone + Send + Sync + 'static {
    /// One list of reports for each question, as `Engine::look`.
    fn look(&self, sources: Vec<Source>, qs: Vec<Question>) -> impl Future<Output = Vec<Vec<Report>>> + Send;
    fn coverage(&self, sources: &[Source], qs: &[Question]) -> impl Future<Output = Coverage> + Send;
    /// Servers that failed too much, and are being left alone, can be asked again.
    fn second_chance(&self) {}
}

impl Archives for Arc<Engine> {
    async fn look(&self, sources: Vec<Source>, qs: Vec<Question>) -> Vec<Vec<Report>> {
        Engine::look(self.clone(), sources, qs, None, |_| {}).await
    }
    async fn coverage(&self, sources: &[Source], qs: &[Question]) -> Coverage {
        Engine::coverage(self, sources, qs).await
    }
    fn second_chance(&self) {
        self.net.second_chance();
    }
}

/// A detection and its answer, which is final.
#[derive(Debug)]
pub struct Settled {
    pub detection: Detection,
    pub group: Group,
    pub outcome: Outcome,
}

impl Settled {
    /// What it is, if somebody says it.
    pub fn kind(&self) -> Option<Kind> {
        (self.group == Group::Explained).then(|| self.outcome.matches.first().map(|m| m.kind)).flatten()
    }

    /// The sources that did not answer about something that nobody has. They are not essential, but they could have it.
    pub fn unheard(&self) -> Vec<&str> {
        if self.group == Group::NobodyHasIt { self.silent().collect() } else { vec![] }
    }

    fn silent(&self) -> impl Iterator<Item = &str> {
        let all = &self.outcome.sources;
        all.iter().filter(|r| !answered(r) && !stood_in(all, r)).map(|r| r.source.as_str())
    }

    fn new(sources: &[Source], detection: Detection, q: Question, mut reports: Vec<Report>) -> Self {
        reports.sort_by_key(|r| sources.iter().position(|f| f.id == r.source));
        let outcome = decide(q.pos, q.error, q.date.to_rfc3339(), reports, None);
        Self { detection, group: Group::of(outcome.verdict), outcome }
    }
}

fn answered(r: &Report) -> bool {
    !matches!(r.status, Status::Failed | Status::Quarantined | Status::Pending)
}

/// Whether another source with the same data did answer.
fn stood_in(all: &[Report], r: &Report) -> bool {
    r.essential.is_some() && all.iter().any(|x| x.essential == r.essential && answered(x))
}

/// The sources by the size of the field that one request of theirs can cover.
struct Stages {
    /// The whole image at once
    sparse: Vec<Source>,
    /// A tile at a time
    dense: Vec<Source>,
    /// One detection at a time: only for those that are still unexplained
    single: Vec<Source>,
}

impl Stages {
    fn of(sources: &[Source]) -> Self {
        // An essential source, or one that can say what something is, must never wait: it would not be asked about all.
        let waits = |f: &Source| (f.one_by_one || f.heavy) && f.essential.is_none() && !f.identifies();
        let (single, rest): (Vec<_>, Vec<_>) = sources.iter().cloned().partition(waits);
        let single = single.into_iter().map(|f| Source { one_by_one: true, ..f }).collect();
        let (sparse, dense) = rest.into_iter().partition(|f| f.sparse || f.protocol.is_local());
        Self { sparse, dense, single }
    }
}

/// Requests that it will take, at least and at most, if nothing fails and no field is too crowded for one answer.
pub fn expected(sources: &[Source], qs: &[Question]) -> (usize, usize) {
    let s = Stages::of(sources);
    let network = |v: &[Source]| groups(v).iter().filter(|g| !g[0].1.protocol.is_local()).count();
    let least = network(&s.sparse) + tiles(qs, (0..qs.len()).collect()).len() * network(&s.dense);
    // At the end, coverage maps too.
    (least, least + qs.len() * (network(&s.single) + 1))
}

/// Splits the positions in halves, by the longer side, until each part fits in a circle.
fn tiles(qs: &[Question], part: Vec<usize>) -> Vec<Vec<usize>> {
    if part.is_empty() {
        return vec![];
    }
    let (centre, radius) = around(&part.iter().map(|i| qs[*i]).collect::<Vec<_>>());
    if radius <= TILE_RADIUS || part.len() < 2 {
        return vec![part];
    }
    let place = |i: usize| {
        let (s, a) = (centre.separation(&qs[i].pos), centre.direction(&qs[i].pos).to_radians());
        (s * a.sin(), s * a.cos())
    };
    let side = |axis: fn((f64, f64)) -> f64| {
        let v = part.iter().map(|i| axis(place(*i)));
        let (low, high) = v.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
        (high - low, (high + low) / 2.0)
    };
    let (wide, tall) = (side(|p| p.0), side(|p| p.1));
    let first = |i: &usize| if wide.0 >= tall.0 { place(*i).0 < wide.1 } else { place(*i).1 < tall.1 };
    let (a, b): (Vec<_>, Vec<_>) = part.iter().copied().partition(first);
    if a.is_empty() || b.is_empty() {
        return vec![part];
    }
    [tiles(qs, a), tiles(qs, b)].concat()
}

/// Puts later reports in the place of the earlier ones of the same source.
fn renew(reports: &mut Vec<Report>, newer: Vec<Report>) {
    for r in newer {
        match reports.iter_mut().find(|x| x.source == r.source) {
            Some(x) => *x = r,
            None => reports.push(r),
        }
    }
}

/// Asks about a list of detections of one image, and hands each one over as soon as its answer is final. This is where a
/// detector plugs in: it only needs its list, when the image was taken and from where.
pub async fn run<A: Archives>(
    archives: &A,
    sources: &[Source],
    mut detections: Vec<Detection>,
    date: DateTime<Utc>,
    observatory: Observatory,
    mut tell: impl FnMut(&Settled) -> Result<(), String>,
) -> Result<Summary, String> {
    let start = Instant::now();
    // With the bare error of a centroid, half of the known stars would look new.
    detections.iter_mut().for_each(|d| d.error = d.error.max(PLACING));
    let question = |d: &Detection| Question { pos: d.pos, error: d.error, date, observatory };
    let qs: Vec<Question> = detections.iter().map(question).collect();
    let mut summary = Summary::default();
    if qs.is_empty() {
        return Ok(summary);
    }
    let stages = Arc::new(Stages::of(sources));
    let sources: Arc<Vec<Source>> = Arc::new(sources.to_vec());
    // Whether a map covers a point only explains an empty answer, so it is left for the end.
    let blind = |v: &[Source]| v.iter().map(|f| Source { moc: None, ..f.clone() }).collect::<Vec<_>>();
    let mut first: Vec<Option<Vec<Report>>> =
        archives.look(blind(&stages.sparse), qs.clone()).await.into_iter().map(Some).collect();
    let mut detections: Vec<Option<Detection>> = detections.into_iter().map(Some).collect();
    let mut left = tiles(&qs, (0..qs.len()).collect()).into_iter();
    let mut running = JoinSet::new();
    let mut waiting = vec![];
    loop {
        while running.len() < JOBS
            && let Some(part) = left.next()
        {
            let tile: Vec<(Detection, Question, Vec<Report>)> = part
                .into_iter()
                .filter_map(|i| Some((detections[i].take()?, qs[i], first.get_mut(i)?.take()?)))
                .collect();
            let (archives, sources, stages) = (archives.clone(), sources.clone(), stages.clone());
            let dense = blind(&stages.dense);
            running.spawn(async move { settle(archives, &sources, &stages, dense, tile).await });
        }
        let Some(done) = running.join_next().await else { break };
        for s in done.map_err(|e| e.to_string())? {
            if s.group.shown() && s.silent().next().is_some() {
                waiting.push(Some((question(&s.detection), s)));
                continue;
            }
            summary.add(&s);
            tell(&s)?;
        }
    }
    if !waiting.is_empty() {
        archives.second_chance();
        let qs: Vec<Question> = waiting.iter().flatten().map(|x| x.0).collect();
        // One tile after another: if a server is still failing, few requests find it out.
        for part in tiles(&qs, (0..qs.len()).collect()) {
            let tile = part.into_iter().filter_map(|i| waiting[i].take()).map(|(q, s)| (s, q)).collect();
            for s in insist(archives.clone(), &sources, &stages, tile).await {
                summary.add(&s);
                tell(&s)?;
            }
        }
    }
    summary.seconds = start.elapsed().as_secs();
    Ok(summary)
}

/// The second and third stages, for the detections of a tile.
async fn settle<A: Archives>(
    archives: A,
    sources: &[Source],
    stages: &Stages,
    mut dense: Vec<Source>,
    tile: Vec<(Detection, Question, Vec<Report>)>,
) -> Vec<Settled> {
    // What failed for the whole image may work for a part of it. Not if another source of its group did answer.
    let again = |f: &&Source| {
        let failed = |v: &[Report]| v.iter().any(|r| r.source == f.id && r.status == Status::Failed && !stood_in(v, r));
        tile.iter().any(|x| failed(&x.2))
    };
    dense.extend(stages.sparse.iter().filter(again).map(|f| Source { moc: None, ..f.clone() }));
    let qs: Vec<Question> = tile.iter().map(|x| x.1).collect();
    let second = archives.look(dense, qs).await;
    let mut out: Vec<(Settled, Question)> = vec![];
    for ((d, q, mut reports), more) in tile.into_iter().zip(second) {
        renew(&mut reports, more);
        out.push((Settled::new(sources, d, q, reports), q));
    }
    // Those sources classify nothing, so they cannot change what somebody already explains.
    let open = |s: &Settled| {
        s.group.shown() || (s.group == Group::Doubtful && !s.outcome.matches.iter().any(|m| m.compatible))
    };
    let (mut ask, mut done): (Vec<_>, Vec<_>) = out.into_iter().partition(|x| open(&x.0));
    let qs: Vec<Question> = ask.iter().map(|x| x.1).collect();
    if !qs.is_empty() {
        let third = archives.look(stages.single.clone(), qs).await;
        ask = ask
            .into_iter()
            .zip(third)
            .map(|((s, q), more)| {
                let mut reports = s.outcome.sources;
                renew(&mut reports, more);
                (Settled::new(sources, s.detection, q, reports), q)
            })
            .collect();
        let (mut shown, rest): (Vec<_>, Vec<_>) = ask.into_iter().partition(|x| x.0.group.shown());
        cover(&archives, sources, &mut shown).await;
        done.extend(rest);
        done.extend(shown);
    }
    done.sort_by_key(|x| x.0.detection.row);
    done.into_iter().map(|x| x.0).collect()
}

/// Adds which catalogues do not even cover the place.
async fn cover<A: Archives>(archives: &A, sources: &[Source], shown: &mut [(Settled, Question)]) {
    let qs: Vec<Question> = shown.iter().map(|x| x.1).collect();
    let coverage = archives.coverage(sources, &qs).await;
    for (i, (s, _)) in shown.iter_mut().enumerate() {
        s.outcome.counts.clear();
        for r in &mut s.outcome.sources {
            if let Some(f) = sources.iter().find(|f| f.id == r.source) {
                coverage.qualify(f, i, r);
            }
            *s.outcome.counts.entry(r.status).or_insert(0) += 1;
        }
    }
}

/// Asks once more those that did not answer about what is still unexplained: a server that failed for a while must not
/// decide what is new.
async fn insist<A: Archives>(
    archives: A,
    sources: &[Source],
    stages: &Stages,
    tile: Vec<(Settled, Question)>,
) -> Vec<Settled> {
    let silent = |f: &&Source| tile.iter().any(|x| x.0.silent().any(|s| s == f.id));
    let again: Vec<Source> =
        [&stages.sparse, &stages.dense, &stages.single].into_iter().flatten().filter(silent).cloned().collect();
    let blind = again.iter().map(|f| Source { moc: None, ..f.clone() }).collect();
    let news = archives.look(blind, tile.iter().map(|x| x.1).collect()).await;
    let mut out = vec![];
    for ((s, q), more) in tile.into_iter().zip(news) {
        let mut reports = s.outcome.sources;
        // What had answered stays, even if it fails now.
        let had = |r: &Report| reports.iter().any(|x| x.source == r.source && answered(x));
        let more = more.into_iter().filter(|r| !had(r)).collect();
        renew(&mut reports, more);
        out.push((Settled::new(sources, s.detection, q, reports), q));
    }
    cover(&archives, &again, &mut out).await;
    out.into_iter().map(|x| x.0).collect()
}

#[derive(Debug, Default, Serialize)]
pub struct Summary {
    pub groups: BTreeMap<Group, usize>,
    /// What the explained ones are
    pub explained_as: BTreeMap<Kind, usize>,
    /// For how many detections of each group an essential source did not answer
    pub essential_unanswered: BTreeMap<String, BTreeMap<Group, usize>>,
    /// Those that nobody has and that their program had already warned about
    pub nobody_has_it_with_flags: usize,
    /// For how many of those that nobody has did each source, not an essential one, not answer
    pub nobody_has_it_unheard: BTreeMap<String, usize>,
    pub seconds: u64,
}

impl Summary {
    fn add(&mut self, s: &Settled) {
        *self.groups.entry(s.group).or_insert(0) += 1;
        if let Some(k) = s.kind() {
            *self.explained_as.entry(k).or_insert(0) += 1;
        }
        for e in &s.outcome.essential_unanswered {
            *self.essential_unanswered.entry(e.clone()).or_default().entry(s.group).or_insert(0) += 1;
        }
        for x in s.unheard() {
            *self.nobody_has_it_unheard.entry(x.into()).or_insert(0) += 1;
        }
        self.nobody_has_it_with_flags += (s.group == Group::NobodyHasIt && !s.detection.flags.is_empty()) as usize;
    }
    pub fn count(&self, g: Group) -> usize {
        self.groups.get(&g).copied().unwrap_or(0)
    }
    pub fn total(&self) -> usize {
        self.groups.values().sum()
    }
}

/// How the answers are written: text, or one JSON object per line.
pub struct Writer<W> {
    pub out: W,
    pub json: bool,
}

const CAUTION: &str = "Something that nobody has is not a discovery: it can be an artefact of the image, a cosmic ray, a \
                       satellite, or something too faint for the surveys";

impl<W: std::io::Write> Writer<W> {
    fn line(&mut self, text: std::fmt::Arguments) -> Result<(), String> {
        writeln!(self.out, "{text}").and_then(|()| self.out.flush()).map_err(|e| e.to_string())
    }

    pub fn header(
        &mut self,
        total: usize,
        unusable: &[Unusable],
        date: DateTime<Utc>,
        place: Observatory,
        requests: (usize, usize),
    ) -> Result<(), String> {
        if !self.json {
            return Ok(());
        }
        let v = json!({"schema": SCHEMA, "version": VERSION, "type": "header", "astrocrab": env!("CARGO_PKG_VERSION"),
            "utc": Utc::now().to_rfc3339(), "date": date.to_rfc3339(), "observatory": place.code(), "detections": total,
            "not_asked": unusable, "requests_expected": {"least": requests.0, "most": requests.1}, "caution": CAUTION});
        self.line(format_args!("{v}"))
    }

    pub fn settled(&mut self, s: &Settled) -> Result<(), String> {
        let (d, o) = (&s.detection, &s.outcome);
        if self.json {
            let mut v = json!({"schema": SCHEMA, "version": VERSION, "type": "detection", "row": d.row, "name": d.name,
                "x": d.x, "y": d.y, "ra": d.pos.ra, "dec": d.pos.dec, "error_arcsec": d.error, "flags": d.flags,
                "group": s.group, "verdict": o.verdict, "reason": o.reason, "kind": s.kind()});
            if s.group.shown() {
                v["unheard"] = s.unheard().into();
                v["outcome"] = serde_json::to_value(o).map_err(|e| e.to_string())?;
            }
            return self.line(format_args!("{v}"));
        }
        if !s.group.shown() {
            return Ok(());
        }
        let Position { ra, dec } = d.pos;
        let pixel = d.x.zip(d.y).map(|(x, y)| format!("  pixel {x:.1},{y:.1}")).unwrap_or_default();
        let flags = if d.flags.is_empty() { String::new() } else { format!("  flags: {}", d.flags.join(", ")) };
        let title = s.group.words().0.to_uppercase();
        self.line(format_args!("{title:<19} {:<14} {ra:>10.6} {dec:>+10.6} ±{:.2}\"{pixel}{flags}", d.name, d.error))?;
        if !s.unheard().is_empty() {
            self.line(format_args!("{:<20}but these did not answer: {}", "", s.unheard().join(", ")))?;
        }
        if s.group == Group::CouldNotBeKnown {
            self.line(format_args!("{:<20}{}", "", o.reason))?;
        }
        if let Some(h) = o.possible_hosts.first() {
            let (name, far, radii) = (clean(&h.name), h.separation_arcsec, h.radii);
            self.line(format_args!("{:<20}{far:.1}\" from the galaxy {name}, {radii:.1} of its radius", ""))?;
        }
        Ok(())
    }

    pub fn summary(&mut self, s: &Summary, unusable: &[Unusable], requests: usize) -> Result<(), String> {
        if self.json {
            let groups: serde_json::Map<_, _> = Group::ALL
                .iter()
                .filter_map(|g| Some((serde_json::to_value(g).ok()?.as_str()?.to_string(), s.count(*g).into())))
                .collect();
            let v = json!({"schema": SCHEMA, "version": VERSION, "type": "summary", "detections": s.total(),
                "groups": groups, "explained_as": s.explained_as, "not_asked": unusable.len(),
                "nobody_has_it_with_flags": s.nobody_has_it_with_flags,
                "nobody_has_it_unheard": s.nobody_has_it_unheard,
                "essential_unanswered": s.essential_unanswered, "requests": requests, "seconds": s.seconds});
            return self.line(format_args!("{v}"));
        }
        if Group::ALL.iter().any(|g| g.shown() && s.count(*g) > 0) {
            self.line(format_args!(""))?;
        }
        let word = |k: &Kind| serde_json::to_value(k).ok().and_then(|v| v.as_str().map(str::to_string));
        for g in Group::ALL {
            let (name, meaning) = g.words();
            let mut more = String::new();
            if g == Group::Explained && !s.explained_as.is_empty() {
                let mut v: Vec<_> = s.explained_as.iter().collect();
                v.sort_by_key(|x| std::cmp::Reverse(x.1));
                let v = v.iter().map(|(k, n)| format!("{n} {}", word(k).unwrap_or_default())).collect::<Vec<_>>();
                more = format!(": {}", v.join(", "));
            }
            if g == Group::NobodyHasIt && s.nobody_has_it_with_flags > 0 {
                more = format!(" ({} with flags)", s.nobody_has_it_with_flags);
            }
            self.line(format_args!("{:>6}  {name:<19} {meaning}{more}", s.count(g)))?;
        }
        self.line(format_args!("{:>6}  in all, in {requests} requests and {} s", s.total(), s.seconds))?;
        if !unusable.is_empty() {
            let rows = unusable.iter().take(10).map(|u| u.row.to_string()).collect::<Vec<_>>().join(", ");
            let and = if unusable.len() > 10 { "..." } else { "" };
            self.line(format_args!("Not asked: {} rows without a usable position (rows {rows}{and})", unusable.len()))?;
        }
        for (e, v) in &s.essential_unanswered {
            let v = v.iter().map(|(g, n)| format!("{n} {}", g.words().0)).collect::<Vec<_>>().join(", ");
            self.line(format_args!("No answer from {e} for: {v}. `astrocrab log` tells why; try them again later"))?;
        }
        if !s.nobody_has_it_unheard.is_empty() {
            let v = s.nobody_has_it_unheard.iter().map(|(x, n)| format!("{x} ({n})")).collect::<Vec<_>>().join(", ");
            self.line(format_args!(
                "Of those that nobody has, some were not answered by: {v}. They are not essential, but they could have \
                 it: ask about those again later"
            ))?;
        }
        if s.explained_as.keys().any(|k| Kind::Galaxy.accepts(*k)) {
            self.line(format_args!(
                "A galaxy explains the light, but not whether it has something new on top: one image cannot tell"
            ))?;
        }
        if s.count(Group::NobodyHasIt) > 0 {
            self.line(format_args!("{CAUTION}"))?;
        }
        Ok(())
    }
}

/// Requests that the engine has sent.
pub fn sent(engine: &Engine) -> usize {
    engine.net.sent.load(Relaxed)
}
