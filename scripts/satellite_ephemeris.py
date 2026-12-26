#!/usr/bin/env python3
"""Topocentric ephemeris of an artificial satellite for `astrocrab moving --ephemeris`, from a two-line element set (TLE).

  uv run --with sgp4 --with astropy scripts/satellite_ephemeris.py TLE_FILE --site LAT,LON,HEIGHT_M \\
      --start 2026-12-26T03:00:00Z --seconds 600 [--step 10] [--max-age-days 14] [--name NAME] [--out FILE.csv]

SGP4 (the `sgp4` package) gives the position in the TEME frame; Astropy moves it to GCRS, the way the documentation of
`astropy.coordinates` does for satellites (https://docs.astropy.org/en/stable/coordinates/satellites.html), and the position
of the observing site is subtracted: what is written is the direction from the site, right ascension and declination in
the GCRS axes, which are those of ICRS. Rows where the satellite is below the horizon of the site (geocentric vertical,
good to 0.2 degrees) are left out, and the TLE must be close to the dates: SGP4 is only good for days from the epoch of a
TLE (an error of a kilometre or more at the epoch, and growing by about a kilometre a day for low orbits), so it refuses
dates farther than --max-age-days from the epoch of the TLE. Light travel time, aberration and refraction are not
included: for a satellite 500 km away they are far below the pixel of any camera, but this is a prediction, not a
measurement, and the TLE is what the user trusts.

The output has the three comment lines that `moving` reads (observer, kind, source) and no other data."""
import argparse
import math
import sys
from datetime import datetime, timedelta, timezone

try:
    import astropy.units as u
    from astropy.coordinates import CartesianRepresentation, EarthLocation, GCRS, TEME
    from astropy.time import Time
    from sgp4 import __version__ as sgp4_version
    from sgp4.api import Satrec, jday
except ImportError as e:  # pragma: no cover
    sys.exit(f"needs the sgp4 and astropy packages: uv run --with sgp4 --with astropy {sys.argv[0]} ... ({e})")


def parse_time(s):
    return datetime.fromisoformat(s.replace("Z", "+00:00")).astimezone(timezone.utc)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("tle")
    ap.add_argument("--site", required=True, help="LAT,LON,HEIGHT_M (degrees, east positive, WGS84 metres)")
    ap.add_argument("--start", required=True)
    ap.add_argument("--seconds", type=float, required=True)
    ap.add_argument("--step", type=float, default=10.0)
    ap.add_argument("--max-age-days", type=float, default=14.0)
    ap.add_argument("--name")
    ap.add_argument("--out")
    a = ap.parse_args()
    lines = [l.strip() for l in open(a.tle) if l.strip()]
    l1, l2 = [l for l in lines if l.startswith("1 ")][0], [l for l in lines if l.startswith("2 ")][0]
    name = a.name or (lines[0] if not lines[0].startswith("1 ") else l1.split()[1])
    sat = Satrec.twoline2rv(l1, l2)
    epoch = datetime(2000, 1, 1, 12, tzinfo=timezone.utc) + timedelta(days=(sat.jdsatepoch + sat.jdsatepochF) - 2451545.0)
    lat, lon, h = [float(x) for x in a.site.split(",")]
    loc = EarthLocation.from_geodetic(lon * u.deg, lat * u.deg, h * u.m)
    start = parse_time(a.start)
    times = [start + timedelta(seconds=s) for s in [i * a.step for i in range(int(a.seconds / a.step) + 1)]]
    for t in (times[0], times[-1]):
        if abs((t - epoch).total_seconds()) > a.max_age_days * 86400:
            sys.exit(f"{t.isoformat()} is {abs((t - epoch).days)} days from the epoch of the TLE ({epoch.isoformat()}): "
                     f"SGP4 is not to be trusted that far (--max-age-days {a.max_age_days})")
    rows, dropped = [], 0
    for t in times:
        jd, fr = jday(t.year, t.month, t.day, t.hour, t.minute, t.second + t.microsecond / 1e6)
        err, r, _ = sat.sgp4(jd, fr)
        if err != 0:
            sys.exit(f"SGP4 failed at {t.isoformat()} with error code {err}")
        at = Time(t)
        gcrs = TEME(CartesianRepresentation(r * u.km), obstime=at).transform_to(GCRS(obstime=at))
        site, _ = loc.get_gcrs_posvel(at)
        v = (gcrs.cartesian - site).xyz.to(u.km).value
        s = site.xyz.to(u.km).value
        rho = math.sqrt(sum(x * x for x in v))
        up = sum(x * y for x, y in zip(v, s)) / (rho * math.sqrt(sum(x * x for x in s)))
        if up < 0:  # below the horizon
            dropped += 1
            continue
        ra = math.degrees(math.atan2(v[1], v[0])) % 360.0
        dec = math.degrees(math.asin(v[2] / rho))
        rows.append(f"{name},{t.strftime('%Y-%m-%dT%H:%M:%S')}Z,{ra:.8f},{dec:.8f}")
    out = [f"# observer: geodetic:{lat},{lon},{h}", "# kind: artificial_satellite",
           f"# source: SGP4 (sgp4 {sgp4_version}) from the TLE of {name}, epoch {epoch.strftime('%Y-%m-%dT%H:%M:%SZ')}; "
           f"TEME to GCRS with astropy {__import__('astropy').__version__}; topocentric; {dropped} rows below the horizon left out",
           "name,utc,ra_deg,dec_deg"] + rows
    text = "\n".join(out) + "\n"
    if a.out:
        open(a.out, "w").write(text)
        print(f"{len(rows)} rows ({dropped} below the horizon) in {a.out}")
    else:
        sys.stdout.write(text)


main()
