//! Transit times and periods: time systems, and how far two of them are from each other. Times are BTJD, that is
//! BJD_TDB - 2457000, in days. At this size an `f64` resolves less than a microsecond.
use serde::Serialize;

pub const BTJD_ZERO: f64 = 2_457_000.0;
/// Julian dates from 1858 to 2132. A BTJD given as BJD, or the other way round, is far outside.
const JULIAN: std::ops::RangeInclusive<f64> = 2_400_000.5..=2_500_000.0;
/// The most that BJD and HJD can differ: the Sun moves around the barycentre (Eastman et al. 2010).
const HELIOCENTRIC: f64 = 4.0 / 86_400.0;
/// The most that a date not corrected for the light travel time can differ from BJD: 499 s to the Sun and those 4.
const UNCORRECTED: f64 = 503.0 / 86_400.0;

/// TAI - UTC in seconds, from each Julian date on. No leap second after 2017 is announced.
const LEAPS: [(f64, f64); 28] = [
    (2_441_317.5, 10.0),
    (2_441_499.5, 11.0),
    (2_441_683.5, 12.0),
    (2_442_048.5, 13.0),
    (2_442_413.5, 14.0),
    (2_442_778.5, 15.0),
    (2_443_144.5, 16.0),
    (2_443_509.5, 17.0),
    (2_443_874.5, 18.0),
    (2_444_239.5, 19.0),
    (2_444_786.5, 20.0),
    (2_445_151.5, 21.0),
    (2_445_516.5, 22.0),
    (2_446_247.5, 23.0),
    (2_447_161.5, 24.0),
    (2_447_892.5, 25.0),
    (2_448_257.5, 26.0),
    (2_448_804.5, 27.0),
    (2_449_169.5, 28.0),
    (2_449_534.5, 29.0),
    (2_450_083.5, 30.0),
    (2_450_630.5, 31.0),
    (2_451_179.5, 32.0),
    (2_453_736.5, 33.0),
    (2_454_832.5, 34.0),
    (2_456_109.5, 35.0),
    (2_457_204.5, 36.0),
    (2_457_754.5, 37.0),
];

/// TDB - UTC in days. Before 1972 it is that of 1972, up to 40 s too long.
fn tdb_minus_utc(julian: f64) -> f64 {
    let leaps = LEAPS.iter().rev().find(|l| julian >= l.0).unwrap_or(&LEAPS[0]).1;
    (32.184 + leaps) / 86_400.0
}

/// The names accepted from the caller. The last three do not say everything, and widen the error.
pub const SYSTEMS: [&str; 9] = ["BJD_TDB", "BTJD", "BJD_UTC", "HJD_TDB", "HJD_UTC", "JD_UTC", "BJD", "HJD", "JD"];

/// A time brought to BTJD, and what is not known about it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Time {
    pub btjd: f64,
    /// What was added to go from UTC to TDB
    pub shift: f64,
    /// The most that it can be wrong because of its time system
    pub doubt: f64,
}

/// Days after BTJD 0 of a number in this system, whatever its name says: the archive writes them in many ways
/// (`BJD-TDB`, `BJD/TDB`, `UTC-BJD`, `JD`, nothing...). `None` if the number is not such a date.
pub fn time(whole: f64, fraction: f64, system: &str) -> Option<Time> {
    let system = system.to_ascii_uppercase();
    let words: Vec<&str> = system.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    let has = |w: &str| words.contains(&w);
    if has("BTJD") {
        let julian = whole + BTJD_ZERO + fraction;
        return JULIAN.contains(&julian).then_some(Time { btjd: whole + fraction, shift: 0.0, doubt: 0.0 });
    }
    let julian = whole + fraction;
    if !JULIAN.contains(&julian) {
        return None;
    }
    let scale = tdb_minus_utc(julian);
    let (mut shift, mut doubt) = (0.0, 0.0);
    if has("UTC") {
        shift = scale;
        doubt += if julian < LEAPS[0].0 { 40.0 / 86_400.0 } else { 0.0 };
    } else if !has("TDB") && !has("TT") {
        // It could be UTC. (TCB is also between both, up to 25 s from TDB.)
        doubt += scale;
    }
    if has("HJD") {
        doubt += HELIOCENTRIC;
    } else if !has("BJD") {
        doubt += UNCORRECTED;
    }
    // The whole days first, so that nothing of the fraction is lost.
    Some(Time { btjd: (whole - BTJD_ZERO) + fraction + shift, shift, doubt })
}

/// The same from the text of the archive, whole days apart from the fraction.
pub fn time_from_text(text: &str, system: &str) -> Option<Time> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    if !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    time(whole.parse().ok()?, format!("0.{fraction}").parse().ok()?, system)
}

/// A number with its 1 sigma errors, both positive: upwards and downwards.
#[derive(Debug, Clone, Copy)]
pub struct Measure {
    pub value: f64,
    pub up: f64,
    pub low: f64,
}
impl Measure {
    fn error(&self, upwards: bool) -> f64 {
        if upwards { self.up } else { self.low }
    }
}

/// What is known of a transit signal. The error of the epoch includes the doubt of its time system.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ephemeris {
    pub period: Option<Measure>,
    pub epoch: Option<Measure>,
}

/// Where the lines are drawn. They go in the header.
#[derive(Debug, Clone, Serialize)]
pub struct Thresholds {
    /// Relative
    pub period_tolerance: f64,
    pub epoch_tolerance_days: f64,
    /// The same in parts of the step, for short periods. The smaller of both counts
    pub epoch_tolerance_phase: f64,
    /// Beyond the tolerance, a difference within these sigmas is not called one
    pub sigmas: f64,
    /// When there is no error: relative to the period, and in days
    pub assumed_period_error: f64,
    pub assumed_epoch_error_days: f64,
}
impl Default for Thresholds {
    fn default() -> Self {
        Self {
            period_tolerance: 0.005,
            epoch_tolerance_days: 0.05,
            epoch_tolerance_phase: 0.05,
            sigmas: 3.0,
            assumed_period_error: 1e-4,
            assumed_epoch_error_days: 0.01,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Agreement {
    Agrees,
    Differs,
    /// The errors are too large to say either
    Undetermined,
}

/// It agrees only if the error also fits in the tolerance, and differs only if it is out of the error too.
fn judge(difference: f64, error: f64, tolerance: f64, sigmas: f64) -> Agreement {
    let d = difference.abs();
    if d > tolerance.max(sigmas * error) {
        Agreement::Differs
    } else if d <= tolerance && error <= tolerance {
        Agreement::Agrees
    } else {
        Agreement::Undetermined
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PeriodCheck {
    pub result: Agreement,
    /// Observed over (catalogue times the ratio), minus 1
    pub relative_difference: f64,
    pub relative_error: f64,
    pub sigmas: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Folded {
    CataloguePeriod,
    ObservedPeriod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Half {
    Same,
    Other,
}

#[derive(Debug, Clone, Serialize)]
pub struct EpochCheck {
    pub result: Agreement,
    /// Observed minus the nearest expected transit
    pub difference_days: f64,
    /// Both epochs, and the period times the cycles
    pub error_days: f64,
    pub sigmas: f64,
    pub tolerance_days: f64,
    /// Periods between both epochs. With P/2 it can end in .5
    pub cycles: f64,
    /// Time between expected transits. None without any period: then both epochs are compared as they are
    pub step_days: Option<f64>,
    pub folded_with: Option<Folded>,
    /// The error covers the whole step: any epoch would do, and this one says nothing
    pub phase_lost: bool,
    /// With P/2 and 2P: whether both epochs fall on the same half of the longer period. None if that is not known
    pub half: Option<Half>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Harmonic {
    pub harmonic: &'static str,
    pub observed_over_catalogue: f64,
    pub period: Option<PeriodCheck>,
    pub epoch: Option<EpochCheck>,
}
impl Harmonic {
    pub fn period_agrees(&self) -> bool {
        self.period.as_ref().is_some_and(|p| p.result == Agreement::Agrees)
    }
    pub fn both_agree(&self) -> bool {
        self.period_agrees() && self.epoch.as_ref().is_some_and(|e| e.result == Agreement::Agrees)
    }
    /// Neither part speaks against it.
    pub fn possible(&self) -> bool {
        self.period.as_ref().is_none_or(|p| p.result != Agreement::Differs)
            && self.epoch.as_ref().is_none_or(|e| e.result != Agreement::Differs)
    }
}

/// Observed period over the one of the catalogue.
const HARMONICS: [(&str, f64); 3] = [("P", 1.0), ("P/2", 0.5), ("2P", 2.0)];

/// The observed signal against one of the catalogue. Without both periods only `P` makes sense.
pub fn compare(seen: &Ephemeris, known: &Ephemeris, t: &Thresholds) -> Vec<Harmonic> {
    let both = seen.period.is_some() && known.period.is_some();
    HARMONICS
        .into_iter()
        .filter(|(_, ratio)| both || *ratio == 1.0)
        .map(|(harmonic, ratio)| Harmonic {
            harmonic,
            observed_over_catalogue: ratio,
            period: seen.period.zip(known.period).map(|(s, k)| periods(s, k, ratio, t)),
            epoch: seen.epoch.zip(known.epoch).map(|(s, k)| epochs(s, k, seen.period, known.period, ratio, t)),
        })
        .collect()
}

fn periods(seen: Measure, known: Measure, ratio: f64, t: &Thresholds) -> PeriodCheck {
    let expected = known.value * ratio;
    let difference = (seen.value - expected) / expected;
    let above = difference >= 0.0;
    // Towards each other: the lower error of the larger one, and the upper error of the smaller one.
    let error = (seen.error(!above) / expected).hypot(known.error(above) / known.value);
    PeriodCheck {
        result: judge(difference, error, t.period_tolerance, t.sigmas),
        relative_difference: difference,
        relative_error: error,
        sigmas: difference.abs() / error,
    }
}

fn epochs(
    seen: Measure,
    known: Measure,
    seen_period: Option<Measure>,
    known_period: Option<Measure>,
    ratio: f64,
    t: &Thresholds,
) -> EpochCheck {
    let apart = seen.value - known.value;
    let (period, folded_with) = match (known_period, seen_period) {
        (Some(p), _) => (Some(p), Some(Folded::CataloguePeriod)),
        (None, Some(p)) => (Some(p), Some(Folded::ObservedPeriod)),
        (None, None) => (None, None),
    };
    // At 2P every observed transit is one of the catalogue, so the step is P. At P/2 half of them fall between two.
    let part = ratio.min(1.0);
    let step = period.map(|p| p.value * part);
    let steps = step.map_or(0.0, |s| (apart / s).round());
    // In one rounding, however many steps there are.
    let difference = step.map_or(apart, |s| (-steps).mul_add(s, apart));
    let cycles = steps * part;
    let error = |late: bool| {
        // Late means that the expected transit is really later: a later epoch, and a longer period if it comes after it.
        let drift = period.map_or(0.0, |p| p.error(late == (cycles >= 0.0)) * cycles);
        seen.error(!late).hypot(known.error(late)).hypot(drift)
    };
    let mine = error(difference >= 0.0);
    let tolerance = step.map_or(t.epoch_tolerance_days, |s| t.epoch_tolerance_days.min(t.epoch_tolerance_phase * s));
    let phase_lost = step.is_some_and(|s| t.sigmas * error(true).max(error(false)) >= s / 2.0);
    let mut result = judge(difference, mine, tolerance, t.sigmas);
    if phase_lost || (step.is_none() && result == Agreement::Differs) {
        // Two single transits at different times can still belong to the same planet.
        result = Agreement::Undetermined;
    }
    let half = if steps % 2.0 == 0.0 { Half::Same } else { Half::Other };
    EpochCheck {
        result,
        difference_days: difference,
        error_days: mine,
        sigmas: difference.abs() / mine,
        tolerance_days: tolerance,
        cycles,
        step_days: step,
        folded_with,
        phase_lost,
        half: (ratio != 1.0 && !phase_lost).then_some(half),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_seconds() {
        // 1 January or 1 July at 0h, always growing by one.
        for w in LEAPS.windows(2) {
            assert!(w[1].0 > w[0].0 && w[1].1 == w[0].1 + 1.0);
        }
        for (julian, _) in LEAPS {
            let day = chrono::DateTime::from_timestamp(((julian - 2_440_587.5) * 86_400.0) as i64, 0).unwrap();
            assert!(
                ["01-01 00:00:00", "07-01 00:00:00"].contains(&&*day.format("%m-%d %H:%M:%S").to_string()),
                "{day}"
            );
        }
        assert!((tdb_minus_utc(2_461_000.0) * 86_400.0 - 69.184).abs() < 1e-9);
    }

    #[test]
    fn each_time_system() {
        let at = |system: &str| time_from_text("2459000.12345678", system).unwrap();
        let utc = 69.184 / 86_400.0;
        for (system, shift, doubt) in [
            ("BJD-TDB", 0.0, 0.0),
            ("BJD_TDB", 0.0, 0.0),
            ("BJD/TDB", 0.0, 0.0),
            ("BJD-TT", 0.0, 0.0),
            ("BJD-UTC", utc, 0.0),
            ("UTC-BJD", utc, 0.0),
            ("BJD", 0.0, utc),
            ("BJD-TBD", 0.0, utc),
            ("BJD-TCB", 0.0, utc),
            ("HJD-TDB", 0.0, HELIOCENTRIC),
            ("HJD-UTC", utc, HELIOCENTRIC),
            ("HJD", 0.0, utc + HELIOCENTRIC),
            ("JD-UTC", utc, UNCORRECTED),
            ("JD", 0.0, utc + UNCORRECTED),
            ("", 0.0, utc + UNCORRECTED),
            ("something else", 0.0, utc + UNCORRECTED),
        ] {
            let t = at(system);
            assert!((t.shift - shift).abs() < 1e-15 && (t.doubt - doubt).abs() < 1e-15, "{system}: {t:?}");
            assert!((t.btjd - (2000.12345678 + shift)).abs() < 1e-12, "{system}: {t:?}");
        }
        assert_eq!(time(2000.0, 0.5, "BTJD").unwrap(), time(2_459_000.0, 0.5, "BJD_TDB").unwrap());
        assert_eq!(time(2000.0, 0.5, "BJD"), None, "it is a BTJD");
        assert_eq!(time(2_459_000.0, 0.5, "BTJD"), None, "it is a BJD");
        for odd in ["", "-1", "1e3", "NaN", "2459000.5x"] {
            assert_eq!(time_from_text(odd, "BJD"), None, "{odd}");
        }
    }
}
