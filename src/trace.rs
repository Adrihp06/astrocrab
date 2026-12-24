//! What happened with every request, and how to say it so that anybody understands it.
//!
//! Requests note themselves in the diary of whoever is asking (`follow`), so nothing else has to pass it around.
//! The address is never noted, only the server: the rest of it carries the position.
use crate::model::{Error, Status, clean};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const ISSUES: &str = "https://github.com/Adrihp06/astrocrab/issues";

/// Why a request was of no use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// The name of the server could not be turned into an address
    NameNotFound,
    /// Nobody picked up at that address
    Unreachable,
    /// The secure connection could not be set up: certificate, protocol...
    Insecure,
    /// It took longer than we wait
    Timeout,
    /// The connection broke halfway
    ConnectionLost,
    /// It sends us to another server, and those are not followed
    Redirected,
    /// 404 and 410: the service is not at that address
    PageGone,
    /// 408, 425 and 429: too many requests
    Busy,
    /// 401 and 403
    Refused,
    /// Any other 4xx: it does not accept the query
    Rejected,
    /// 5xx
    ServerError,
    /// It answers, and the answer says that the service is failing
    ReportedFailure,
    /// It answers something we cannot trust: other columns, other units, half a file...
    Unreadable,
    /// More rows or bytes than we take: some would be missing
    TooMuch,
    /// Many failures in a row during a full sweep, so the rest of its services were not asked
    LeftAlone,
    /// The copy on this computer is missing or too old
    StaleCopy,
    /// Our own fault
    Internal,
}

impl Problem {
    pub fn explain(self) -> &'static str {
        match self {
            Self::NameNotFound => "the name of the server could not be found on the internet",
            Self::Unreachable => "the server does not accept connections",
            Self::Insecure => "a secure connection could not be made",
            Self::Timeout => "the server took too long",
            Self::ConnectionLost => "the connection broke before the answer was complete",
            Self::Redirected => "the service sends us to another server, and Astrocrab does not follow that",
            Self::PageGone => "the server works, but the service is not there now",
            Self::Busy => "the server says it is getting too many requests",
            Self::Refused => "the server does not let us in",
            Self::Rejected => "the server does not accept the query",
            Self::ServerError => "the server has an internal failure",
            Self::ReportedFailure => "the service answers that it is failing",
            Self::Unreadable => {
                "it answered, but not in the way Astrocrab knows how to read, so nothing of it was used"
            }
            Self::TooMuch => "there are too many objects here for a complete answer",
            Self::LeftAlone => "its server failed too many times in a row during the sweep, so it was not asked",
            Self::StaleCopy => "the copy on this computer is missing or too old, and could not be renewed",
            Self::Internal => "Astrocrab itself failed",
        }
    }

    pub fn advice(self) -> &'static str {
        match self {
            Self::NameNotFound => "Check the connection of this computer. If the others answer, the server is down",
            Self::Unreachable | Self::ConnectionLost | Self::ServerError | Self::ReportedFailure | Self::StaleCopy => {
                "It usually comes back by itself: try again later"
            }
            Self::Timeout => "It is probably overloaded: try again in a few minutes",
            Self::Busy => "Wait a few minutes, and ask for fewer positions at a time",
            Self::LeftAlone => "It usually comes back by itself: try again later",
            Self::PageGone => "Under maintenance, or moved for good. If it lasts for days, report it",
            Self::TooMuch => "Ask for a smaller area",
            Self::Insecure | Self::Redirected | Self::Refused | Self::Rejected | Self::Unreadable | Self::Internal => {
                "It will hardly get better by itself. Look for a newer version, or report it"
            }
        }
    }

    /// Whether it tends to go away with nobody touching anything here.
    pub fn temporary(self) -> bool {
        !matches!(
            self,
            Self::Insecure
                | Self::Redirected
                | Self::Refused
                | Self::Rejected
                | Self::Unreadable
                | Self::TooMuch
                | Self::Internal
        )
    }

    /// As it is written in JSON and in the log.
    pub fn code(self) -> String {
        serde_json::to_value(self).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    }
    pub fn from_code(s: &str) -> Option<Self> {
        serde_json::from_value(s.into()).ok()
    }

    pub fn of_status(code: u16) -> Option<Self> {
        match code {
            200 | 204 => None,
            404 | 410 => Some(Self::PageGone),
            408 | 425 | 429 => Some(Self::Busy),
            401 | 403 => Some(Self::Refused),
            500..=599 => Some(Self::ServerError),
            _ => Some(Self::Rejected),
        }
    }

    /// For what is found out once the answer is here.
    fn of_content(e: &Error) -> Self {
        match e {
            Error::Outage(_) => Self::ReportedFailure,
            Error::Contract(_) => Self::Unreadable,
            Error::Truncated(_) => Self::TooMuch,
        }
    }
}

/// One request to one server.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attempt {
    pub server: String,
    /// False if it was left alone because it had just failed several times. `problem` is then the one it had
    pub asked: bool,
    /// `None` if the answer was good
    pub problem: Option<Problem>,
    /// What the server or the system said, word for word
    pub detail: Option<String>,
    pub http_status: Option<u16>,
    pub bytes: u64,
    /// Since this source began to be asked
    pub started_ms: u64,
    /// Waiting for our own turn, so as not to overload the server
    pub queued_ms: u64,
    pub ms: u64,
    /// One request for several sources. If it fails, each one is asked on its own
    pub shared: bool,
}

impl Attempt {
    pub fn left_alone(host: &str, problem: Problem, why: String) -> Self {
        Self {
            server: host.into(),
            asked: false,
            problem: Some(problem),
            detail: Some(clean(&why)),
            http_status: None,
            bytes: 0,
            started_ms: 0,
            queued_ms: 0,
            ms: 0,
            shared: false,
        }
    }

    /// Asking for too much is not a fault: it is asked again for less.
    pub fn failed(&self) -> bool {
        self.problem.is_some_and(|p| p != Problem::TooMuch)
    }

    pub fn line(&self) -> String {
        let took = format!("{:.1} s", self.ms as f64 / 1000.0);
        let queue = if self.queued_ms >= 1000 {
            format!(", after queueing {:.0} s", self.queued_ms as f64 / 1000.0)
        } else {
            String::new()
        };
        let what = match (self.problem, &self.detail) {
            (None, _) => format!("ok, {} kB in {took}{queue}", self.bytes.div_ceil(1000)),
            (_, Some(d)) if !self.asked => format!("not asked for five minutes, after {d}"),
            (Some(_), Some(d)) => format!("{d} ({took}{queue})"),
            (Some(p), None) => format!("{} ({took}{queue})", p.explain()),
        };
        format!("{}: {what}{}", self.server, if self.shared { " [request shared with other sources]" } else { "" })
    }
}

/// Why a source gave no answer, for people.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failure {
    pub problem: Problem,
    pub explanation: String,
    pub advice: String,
    pub temporary: bool,
    /// What this absence means for the result
    pub consequence: String,
    /// First of the earlier failures in a row (`None`: this is the first), and last time it answered. Both in UTC,
    /// and as far as the log goes
    pub failing_since: Option<String>,
    pub last_answer: Option<String>,
}

/// The problem that says most: one that will not go away by itself must not hide behind a passing one.
pub fn main_problem(attempts: &[Attempt], e: Option<&Error>) -> Problem {
    let all: Vec<Problem> = attempts.iter().filter(|a| !a.shared).filter_map(|a| a.problem).collect();
    let lasting = all.iter().find(|p| !p.temporary());
    lasting.or(all.first()).copied().unwrap_or(match e {
        Some(Error::Contract(_)) => Problem::Unreadable,
        Some(Error::Truncated(_)) => Problem::TooMuch,
        _ => Problem::Internal,
    })
}

pub fn failure(problem: Problem, essential: Option<&str>) -> Failure {
    let consequence = match essential {
        Some(g) => format!("it is essential ({g}): without it, \"not found\" can never be the answer"),
        None => "the answer stands, but an object that only this source has would be missed".into(),
    };
    Failure {
        problem,
        explanation: problem.explain().into(),
        advice: if (problem.temporary() && problem != Problem::PageGone) || problem == Problem::TooMuch {
            problem.advice().into()
        } else {
            format!("{}: {ISSUES}", problem.advice())
        },
        temporary: problem.temporary(),
        consequence,
        failing_since: None,
        last_answer: None,
    }
}

/// When nothing at all can be reached, the fault is hardly theirs.
pub fn nothing_works<'a>(reports: impl Iterator<Item = (Status, &'a [Attempt])>) -> bool {
    let mut servers = BTreeSet::new();
    for (status, attempts) in reports {
        for a in attempts {
            let unreachable = matches!(
                a.problem,
                Some(Problem::NameNotFound | Problem::Unreachable | Problem::Timeout | Problem::ConnectionLost)
            );
            if !unreachable {
                return false;
            }
            servers.insert(a.server.as_str());
        }
        // No attempts and an answer: it came from the copy on this computer, which proves nothing either way.
        if attempts.is_empty() && status == Status::Pending {
            return false;
        }
    }
    servers.len() >= 3
}

struct Diary {
    who: String,
    start: Instant,
    attempts: Vec<Attempt>,
}

tokio::task_local! {
    static DIARY: RefCell<Diary>;
}
static LIVE: OnceLock<Instant> = OnceLock::new();

/// From now on, every request is also told on the standard error as it ends.
pub fn tell_live() {
    let _ = LIVE.set(Instant::now());
}

fn tell(who: &str, what: &str) {
    if let Some(t) = LIVE.get() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "[{:6.1} s] {who:<12} {what}", t.elapsed().as_secs_f64());
    }
}

/// Runs something and returns, with its result, every request it made. Several can run at once on one task.
pub async fn follow<T>(who: &str, work: impl Future<Output = T>) -> (T, Vec<Attempt>) {
    let diary = Diary { who: who.into(), start: Instant::now(), attempts: vec![] };
    DIARY
        .scope(RefCell::new(diary), async {
            let r = work.await;
            (r, DIARY.with(|d| std::mem::take(&mut d.borrow_mut().attempts)))
        })
        .await
}

/// Where a request is in its diary, to add what is found out about it later.
pub type Page = Option<usize>;

/// Notes a request that has just ended.
pub fn note(mut a: Attempt) -> Page {
    a.detail = a.detail.map(|d| clean(&d));
    let line = a.line();
    let noted = DIARY.try_with(|d| {
        let mut d = d.borrow_mut();
        a.started_ms = (d.start.elapsed().saturating_sub(Duration::from_millis(a.ms + a.queued_ms))).as_millis() as u64;
        tell(&d.who, &line);
        d.attempts.push(a);
        d.attempts.len() - 1
    });
    if noted.is_err() {
        tell("-", &line);
    }
    noted.ok()
}

/// The answer arrived, but it was of no use.
pub fn spoiled(page: Page, e: &Error) {
    let Some(n) = page else { return };
    let _ = DIARY.try_with(|d| {
        let mut d = d.borrow_mut();
        let who = d.who.clone();
        if let Some(a) = d.attempts.get_mut(n) {
            // What the server itself said about a bad status is worth more than its number.
            a.problem = a.problem.or(Some(Problem::of_content(e)));
            let own = format!("{}: ", a.server);
            let said = clean(e.message().trim_start_matches(&own));
            if a.detail.as_ref() != Some(&said) {
                tell(&who, &format!("{own}of no use: {said}"));
                a.detail = Some(said);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attempt(server: &str, problem: Option<Problem>) -> Attempt {
        Attempt { asked: true, problem, detail: None, ..Attempt::left_alone(server, Problem::Busy, String::new()) }
    }

    #[test]
    fn every_problem_is_explained_and_survives_the_log() {
        use Problem::*;
        for p in [
            NameNotFound,
            Unreachable,
            Insecure,
            Timeout,
            ConnectionLost,
            Redirected,
            PageGone,
            Busy,
            Refused,
            Rejected,
            ServerError,
            ReportedFailure,
            Unreadable,
            TooMuch,
            LeftAlone,
            StaleCopy,
            Internal,
        ] {
            assert!(!p.explain().is_empty() && !p.advice().is_empty());
            assert_eq!(Problem::from_code(&p.code()), Some(p));
        }
    }

    #[test]
    fn a_lasting_problem_does_not_hide_behind_a_passing_one() {
        let v = [attempt("a", Some(Problem::Timeout)), attempt("b", Some(Problem::Unreadable))];
        assert_eq!(main_problem(&v, None), Problem::Unreadable);
        let v = [Attempt::left_alone("a", Problem::PageGone, "3 failures".into())];
        assert_eq!(main_problem(&v, None), Problem::PageGone, "the cause is told, not that it was left alone");
        assert_eq!(main_problem(&[], Some(&Error::Contract("x".into()))), Problem::Unreadable);
    }

    #[test]
    fn our_own_connection_is_blamed_only_when_nothing_answers() {
        let bad: Vec<_> = ["a", "b", "c"].map(|s| [attempt(s, Some(Problem::NameNotFound))]).into();
        let list = |v: &[[Attempt; 1]]| nothing_works(v.iter().map(|a| (Status::Failed, a.as_slice())));
        assert!(list(&bad));
        assert!(!list(&bad[..2]), "two servers prove little");
        let mut one = bad.clone();
        one[1][0].problem = Some(Problem::ServerError);
        assert!(!list(&one), "a server that answers 500 has been reached");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn each_one_keeps_its_own_diary() {
        let ask = |who: &'static str, n: usize| {
            follow(who, async move {
                for _ in 0..n {
                    let page = note(attempt(who, None));
                    tokio::task::yield_now().await;
                    if n == 2 {
                        spoiled(page, &Error::Contract("no column\u{1b}[31m ra".into()));
                    }
                }
            })
        };
        let (a, b) = tokio::join!(ask("a", 2), ask("b", 3));
        assert_eq!((a.1.len(), b.1.len()), (2, 3));
        assert!(a.1.iter().all(|x| x.server == "a" && x.problem == Some(Problem::Unreadable)));
        assert!(!a.1[0].detail.as_ref().unwrap().contains('\u{1b}'));
        assert!(b.1.iter().all(|x| x.server == "b" && !x.failed()));
        assert_eq!(note(attempt("nobody listens", None)), None);
    }
}
