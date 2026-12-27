"""Rebuild the release assessment from committed scores without network access."""

import argparse
import csv
import hashlib
import math
from pathlib import Path

import numpy as np

DOCS = Path(__file__).resolve().parents[2] / "docs"
ROOT = DOCS / "science-data"
FIELDS = ["sdss", "ztf", "wise"]
TOOLS = ["astrocrab", "noisechisel"]
NAME = dict(zip(TOOLS, ["Astrocrab", "NoiseChisel"], strict=True))
PARTS = []


def text(paragraph):
    PARTS.append(paragraph.strip())


def table(header, rows):
    def line(cells):
        assert len(cells) == len(header)
        return "| " + " | ".join(str(s).replace("|", "&#124;") for s in cells) + " |"

    text("\n".join([line(header), line(["---"] * len(header)), *map(line, rows)]))


def read(name, folder="test"):
    files = [f"{name}-{s}.csv" for s in FIELDS] if name != "hosts" else ["hosts.csv"]
    rows = []
    for filename in files:
        with (ROOT / folder / filename).open(newline="", encoding="utf-8") as f:
            rows.extend(csv.DictReader(f))
    return rows


def select(rows, **where):
    return [r for r in rows if all(r[k] == str(v) for k, v in where.items())]


def total(rows, key):
    return sum(int(r[key]) for r in rows if r[key])


def values(rows, key):
    return np.array([float(r[key]) for r in rows if r[key]], dtype=float)


def rate(k, n):
    if n == 0:
        return "—"
    z = 1.959963984540054
    p = k / n
    w = 1 + z * z / n
    c = (p + z * z / (2 * n)) / w
    h = z / w * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n))
    return f"{k}/{n} · {p:.1%} ({max(0, c - h) * 100:.1f}–{min(1, c + h) * 100:.1f})"


def paired(rows, key, groups, layouts):
    # A draw selects three fields, then whole layouts inside each drawn field.
    # Both methods see the same sets, including their repetitions.
    counts = []
    for g in groups:
        r = select(rows, **g)
        by_layout = [[select(r, survey=s, layout=i) for i in range(layouts)] for s in FIELDS]
        assert len({len(a) for b in by_layout for a in b}) == 1
        counts.append([[total(a, key) / len(a) for a in b] for b in by_layout])
    rng = np.random.default_rng(73017)
    f = rng.integers(len(FIELDS), size=(10000, len(FIELDS), 1))
    i = rng.integers(layouts, size=(10000, len(FIELDS), layouts))
    return np.array(counts)[:, f, i].mean(axis=(2, 3)) * 100


def interval(a):
    lo, hi = np.percentile(a, [2.5, 97.5])
    return f"{lo:.1f}–{hi:.1f}"


def repetitions():
    rows = read("repeats")
    per = read("recovery")
    null = select(rows, kind="null_and_cosmics")
    injected = select(rows, kind="injected")
    assert len(per) == 768 and len(null) == len(injected) == 48
    assert total(null, "review") == 0
    assert total(injected, "duplicate") == total(injected, "failed_service") == 12
    assert all(int(r["eligible"]) == 5 for r in rows)
    boot = paired(per, "hit", [{}], 16)[0]
    text("## What survived five exposures?")
    text(
        f"Of {len(per)} planted stars, [investigate](investigate.md) put {total(per, 'hit')} on the review list ({total(per, 'hit') / len(per):.1%}, descriptive 95% interval {interval(boot)}%). "
        "The backgrounds are disjoint patches presented as separate exposures. Each row gives clean recoveries over injections at the stated nominal signal-to-noise ratio. Masked repetitions are separate from clean reviews."
    )
    rows = []
    detail = []
    for s in FIELDS:
        p = select(per, survey=s)
        r = select(injected, survey=s)
        assert not any(int(x["hit"]) and int(x["masked"]) for x in p)
        cuts = [select(p, snr=str(float(v))) for v in (4, 7, 12, 22)]
        rows.append(
            [
                s.upper(),
                *[f"{total(t, 'hit')}/{len(t)}" for t in cuts],
                f"{total(p, 'masked')}/{len(p)}",
                total(r, "extra"),
            ]
        )
        detail.append(
            [
                s.upper(),
                *[f"{total(r, k)}/16" for k in ("central", "moving_true", "sensor_true")],
                total(r, "ambiguous"),
                total(r, "unassessed"),
            ]
        )
    table(["Field", "4", "7", "12", "22", "Masked", "Extra reviews"], rows)
    text(
        "WISE has extensive invalid pixels. A source may be visible on several frames and still lack clean measurements. Extra reviews on archive backgrounds can include real sky structure. The next table checks the central reference, the specific mover and the stationary detector pattern. The last two columns count positions across all injected series, including unrelated detections."
    )
    table(["Field", "Center", "Mover", "Defect", "Ambiguous", "Unassessed"], detail)
    text(
        f"Independent noise and single-pixel hits produced 0 reviews in {len(null)} series. For a constant Poisson rate and independent series, the one-sided 95% upper limit is {(-math.log(0.05) / len(null)):.3f} reviews per five-frame series. All 12 duplicate trials kept the epoch count unchanged. All 12 incomplete-catalogue trials prevented a clean review."
    )


def diffuse():
    data = read("diffuse")
    fields = read("fields")
    times = read("time")
    boot = paired(data, "recovered", [{"method": k} for k in TOOLS], 4)
    text("## Diffuse light at the pilot settings")
    text(
        "The two thresholds were matched on pilot false alarms. Both stayed fixed for the test. A recovery needs at least 20% of the injected light on newly positive pixels. Large blends can pass this test. The results describe these masks and this definition of recovery."
    )
    summary = []
    detail = []
    loss = []
    for j, k in enumerate(TOOLS):
        a = select(data, method=k)
        assert len(a) == 648
        for s in FIELDS + [None]:
            p = a if s is None else select(a, survey=s)
            f = select(fields, method=k, kind="null", **({} if s is None else {"survey": s}))
            n = total(p, "recovered")
            mp = total(f, "pixels") / 1e6
            count = total(f, "components")
            if s is None:
                summary.append(
                    [
                        NAME[k],
                        f"{n}/{len(p)}",
                        f"{n / len(p):.1%}",
                        interval(boot[j]),
                        f"{count}/{mp:.2f}",
                        f"{count / mp:.2f}",
                    ]
                )
                yes = select(p, recovered=1)
                loss.append(
                    [
                        NAME[k],
                        f"{np.median(values(p, 'overlap_before')):.1%}",
                        f"{np.median(values(p, 'fraction')):.1%}",
                        f"{np.median(values(p, 'net')):.1%}",
                        f"{np.median(values(yes, 'net')):.1%}",
                        f"{total(yes, 'shared')}/{n}",
                    ]
                )
            else:
                detail.append(
                    [
                        s.upper(),
                        NAME[k],
                        f"{n}/{len(p)}",
                        f"{count / mp:.2f}",
                        f"{count / values(f, 'area_arcmin2').sum():.4f}",
                        f"{total(f, 'pixels_in_mask') / (mp * 1e6):.2%}",
                    ]
                )
    table(["Method", "Found", "Rate", "95% range (%)", "Islands / Mpx tested", "False / Mpx"], summary)
    lo, hi = np.percentile(boot[0] - boot[1], [2.5, 97.5])
    d = (
        total(select(data, method=TOOLS[0]), "recovered") - total(select(data, method=TOOLS[1]), "recovered")
    ) / 648
    text(
        f"The paired difference in recovery (Astrocrab minus NoiseChisel) was {d * 100:+.1f} percentage points. The 95% interval runs from {lo:+.1f} to {hi:+.1f} points. False islands use Gaussian nulls with masks, a gradient and approximate neighbor correlation. Sky areas use nominal pixel scales."
    )
    table(["Field", "Method", "Found", "False / Mpx", "False / arcmin²", "Null area marked"], detail)
    text(
        "Light fractions below are medians. Original overlap measures injected light landing on an existing detection. Newly marked light excludes that overlap. Net light also subtracts the change in estimated sky. The first three fractions include failures and flux lost in holes. Shared counts recovered objects assigned to the same dominant island as another recovery."
    )
    table(["Method", "Original overlap", "Newly marked", "Net, all", "Net, found", "Shared"], loss)
    text("### Recovery by shape and peak")
    rows = []
    for shape in ["galaxy", "halo", "stream"]:
        for k in TOOLS:
            p = select(data, method=k, shape=shape)
            rows.append(
                [
                    shape.capitalize(),
                    NAME[k],
                    *[
                        f"{total(a, 'recovered')}/{len(a)}"
                        for a in [select(p, peak_sigma=v) for v in (0.2, 0.45, 0.85)]
                    ],
                ]
            )
    table(["Profile", "Method", "0.20 σ", "0.45 σ", "0.85 σ"], rows)
    rows = []
    for shape in ["galaxy", "halo", "stream"]:
        for size in sorted(set(values(select(data, shape=shape), "size_px"))):
            p = select(data, shape=shape, size_px=size)
            a, b = [select(p, method=k) for k in TOOLS]
            arc = values(p, "arcsec")
            rows.append(
                [
                    shape.capitalize(),
                    f"{size:g}",
                    f"{arc.min():.2f}–{arc.max():.2f}",
                    f"{total(a, 'recovered')}/{len(a)}",
                    f"{total(b, 'recovered')}/{len(b)}",
                ]
            )
    text("### Recovery by scale")
    text(
        "The sizes give disk scale lengths, halo radii and transverse stream widths. The angular range spans the three image scales."
    )
    table(["Profile", "Pixels", "Arcsec", "Astrocrab", "NoiseChisel"], rows)
    text("### Time and memory on one thread")
    text(
        f"Each entry covers 32 interleaved command runs on one logical CPU. Timings include input and output. Both produce the detection map. Stages, sky outputs and file sizes differ. Median CPU time, resident memory and output size accompany elapsed times. System load ranged from {values(times, 'load').min():.1f} to {values(times, 'load').max():.1f}. The p95 is sensitive to competing work."
    )
    rows = []
    for s in FIELDS:
        for k in TOOLS:
            t = select(times, survey=s, method=k)
            assert len(t) == 32 and len({x["detection_sha256"] for x in t}) == 1
            w = values(t, "wall_ms")
            rows.append(
                [
                    s.upper(),
                    NAME[k],
                    f"{np.median(w):.1f}",
                    f"{np.percentile(w, 95):.1f}",
                    f"{np.median(values(t, 'cpu_ms')):.1f}",
                    f"{np.median(values(t, 'peak_kib')) / 1024:.1f}",
                    f"{np.median(values(t, 'output_bytes')) / 1024:.0f}",
                ]
            )
    table(["Field", "Method", "Median ms", "p95 ms", "CPU ms", "Peak MiB", "Output KiB"], rows)


def calibrations():
    ast = read("astrometry")
    photo = read("lightcurve")
    psf = read("psf")
    text("## Position checks")
    text(
        "The reference stars move from 2016.0 to the simulated observation date. The planted header offset is up to three pixels in each coordinate. A failing header can still have an accurate measured correction. Error is the distance from the planted vector. Cross-validation uses held-out pairs after association. All columns after the counts use pixels."
    )
    rows = []
    for s in FIELDS:
        a = select(ast, survey=s)
        err = values(a, "offset")
        cv = values(a, "cross_p95")
        rows.append(
            [
                s.upper(),
                f"{len(err)}/{len(a)}",
                f"{len(cv)}/{len(a)}",
                f"{np.median(err):.5f}",
                f"{np.max(err):.5f}",
                f"{np.median(cv):.4f}" if len(cv) else "—",
            ]
        )
    table(["Field", "Offset fitted", "Four folds", "Median error", "Max error", "Median fold p95"], rows)
    text(
        "A missing solution is an inconclusive position check. Only one WISE layout supported a shift. The small errors for successful associations cannot be used as a general astrometric precision."
    )
    text("## Differential photometry")
    text(
        "The simulated star dimmed to 75% of baseline during two of ten exposures. The model varies transparency and width. It adds four reference stars, including one deliberately unstable star. Each archive frame uses a different background patch. This stresses crowded or clipped measurements. A real time series usually has more common structure across frames."
    )
    assert len(photo) == 480
    g = select(photo, kind="gaussian")
    assert len(g) == 240 and all(r["excluded"] == "unstable_comparison" for r in g)
    diff = values(photo, "photutils8_abs_difference")
    assert max(diff) < 1.0e-4

    def cases():
        return [("Gaussian", g)] + [(s.upper(), select(photo, survey=s, kind="archive")) for s in FIELDS]

    rows = []
    for label, a in cases():
        n = len(a)
        rows.append(
            [
                label,
                f"{len(values(a, 'flux'))}/{n}",
                f"{len(values(a, 'ratio'))}/{n}",
                sum("masked_aperture" in x["flags"] for x in a),
                sum("flagged_detection" in x["flags"] for x in a),
                sum("comparison_stability_unchecked" in x["flags"] for x in a),
            ]
        )
    table(["Background", "Flux", "Ratio", "Masked", "Flagged detection", "Stability unchecked"], rows)
    text(
        f"Flags overlap. All 24 Gaussian layouts excluded the variable comparison. The ratios on the SDSS background carry the stability warning. With no common, verifiable set, some frames retain only the aperture flux. All {len(diff)} finite weight comparisons against Photutils agreed within 0.0001 flux units using the same sky. The clipped aperture and clipped sky checks passed in each layout and background mode."
    )
    text("### Flux and uncertainty")
    text(
        "Bias and scatter below use measured minus injected flux in aperture units. The reference integrates the exact circle. Scatter is 1.4826 times the median absolute deviation. Coverage counts use the reported error for each usable measurement. A background-only error can miss contamination or source noise."
    )

    def stats(x, sigma):
        if not len(x):
            return ["—"] * 4
        m = np.median(x)
        return [
            f"{m:+.4f}",
            f"{1.4826 * np.median(np.abs(x - m)):.4f}",
            *[f"{sum(np.abs(sigma) <= v)}/{len(x)}" for v in (1, 2)],
        ]

    rows = []
    for label, a in cases():
        use = [r for r in a if r["error_in_sigma"]]
        rows.append(
            [label, *stats(values(use, "flux") - values(use, "truth"), values(use, "error_in_sigma"))]
        )
    table(["Background", "Bias", "Scatter", "Within 1 σ", "Within 2 σ"], rows)
    text("### Depth of the dip")
    rows = []
    for label, a in cases():
        dip = [r for r in a if float(r["target_ratio"]) < 1]
        use = [r for r in dip if r["ratio"] and r["ratio_err"] and float(r["ratio_err"]) > 0]
        x = values(use, "ratio") - values(use, "target_ratio")
        rows.append([label, f"{len(x)}/{len(dip)}", *stats(x, x / values(use, "ratio_err"))])
    table(["Background", "Usable", "Bias from 0.75", "Scatter", "Within 1 σ", "Within 2 σ"], rows)
    text("## Subtraction and varying star widths")
    text(
        "Each pair has 121 stars and one of four width gradients. A planted 600-unit point source is recovered only with one candidate within two pixels. Counts include degraded subtractions. The global fit is the default. The optional spatial fit must pass its validation gates or keep the global model."
    )
    rows = []
    detail = []
    for s in FIELDS:
        for option in ("global", "trial"):
            a = select(psf, survey=s, requested=option)
            yes = select(a, truth="600.0")
            no = select(a, truth="0.0")
            assert len(yes) == len(no) == 8
            ok = total(yes, "recovered")
            b = values(yes, "measured") - 600
            assert len(b) == ok
            rows.append(
                [
                    s.upper(),
                    option,
                    f"{ok}/{len(yes)}",
                    sum(bool(r["rejected"]) for r in a),
                    sum(bool(r["warnings"]) for r in a),
                    len(select(a, selected="global")) if option == "trial" else "—",
                    len(select(a, calibrated="True")),
                ]
            )
            detail.append(
                [
                    s.upper(),
                    option,
                    f"{np.median(b):+.1f}" if ok else "—",
                    f"{np.max(np.abs(b)):.1f}" if ok else "—",
                    total(yes, "positive") + total(yes, "negative") - ok,
                    total(no, "positive"),
                    total(no, "negative"),
                ]
            )
    table(["Field", "Fit", "Found", "Rejected", "Warned", "Fallback", "Calibrated"], rows)
    text(
        "Counts after the recovery column refer to all 16 comparisons in each row. The next table gives flux errors for recoveries, other residuals in the injected pairs and both signs in pairs without a planted source. Different background patches can leave unmatched light. Residuals here include genuine image differences."
    )
    table(
        ["Field", "Fit", "Median error", "Max absolute", "Others", "No injection +", "No injection −"], detail
    )
    trials = select(psf, requested="trial")
    chosen = select(trials, selected="bilinear_quadrants")
    text(
        f"The trial selected a spatial kernel in {len(chosen)}/{len(trials)} comparisons. In those pairs, the median stellar validation residual fell from {np.median(values(chosen, 'global_median')):.1%} to {np.median(values(chosen, 'local_median')):.1%}. Selection depends on this residual. "
        f"Only {len(select(chosen, calibrated='True'))}/{len(chosen)} of the selected pairs passed the separate calibration checks. Smaller residuals alone cannot validate a flux or detection limit."
    )


def hosts():
    scores = read("hosts")
    pair = select(scores, trial="pair")
    assert len(pair) == 2203 and len(scores) == 4 * len(pair)
    text("## How much does catalogue coverage matter?")
    text(
        "We scored the production host ranker on 2,203 additional supernovae. The reference center is inferred from historical offsets. Agreement tests a position. It cannot confirm which galaxy physically hosted an event. Each row gives a count, percentage and 95% Wilson interval. The available subset requires a compatible center in the supplied cones."
    )
    rows = []
    for label, r in [
        ("All", pair),
        ("B brighter than 16", select(pair, blue="B<16")),
        ("B of 16 or fainter", select(pair, blue="B>=16")),
        ("No B magnitude", select(pair, blue="missing")),
        ("Crowded", select(pair, crowded=1)),
        ("Less crowded", select(pair, crowded=0)),
    ]:
        sure = select(r, sure=1)
        assert all(not int(x["overlaps"]) for x in sure)
        a = total(r, "agrees")
        rows.append(
            [label, rate(a, len(r)), rate(a, total(r, "available")), rate(total(sure, "agrees"), len(sure))]
        )
    table(["Subset", "Agreement, all", "If available", "Among sure"], rows)
    text(
        f"In the two-catalogue trial {total(pair, 'listed')} shortlists contained a compatible center. {total(pair, 'multiple')} shortlists had multiple possibilities. In {total(pair, 'overlaps')} cases the preferred galaxy had competing alternatives. None of those was marked `sure`. Brightness and crowding are separate partitions."
    )
    rows = []
    for trial, label in [
        ("pair", "PGC and SGA"),
        ("no_sga", "SGA outage"),
        ("withheld", "Compatible centers hidden"),
        ("outage", "Total outage"),
    ]:
        r = select(scores, trial=trial)
        assert len(r) == len(pair)
        assert trial == "pair" or not total(r, "sure") or trial == "withheld"
        assert not total(r, "answered") if trial == "outage" else True
        rows.append(
            [
                label,
                total(r, "available"),
                total(r, "answered"),
                len(r) - total(r, "answered"),
                total(r, "agrees"),
                rate(total(r, "sure"), len(r)),
            ]
        )
    table(["Trial", "Available", "Answered", "Unanswered", "Agree", "Sure / all"], rows)
    hidden = select(scores, trial="withheld")
    text(
        f"**Silent omissions remain a risk.** Removing every compatible center without signalling an outage still produced {total(hidden, 'sure')} strong assignments among {total(hidden, 'answered')} answers. The flag describes the geometry of the available alternatives. Check catalogue depth, image structure and independent sources before assigning a host."
    )


def report():
    text("# Recovery and false alarms")
    text(
        "Astrocrab 0.7.0 was tested on planted signals in three held-out backgrounds and a separate set of historical supernovae. The most useful distinctions are between clean and masked detections, measured and calibrated flux, and a missing record versus a catalogue that never answered."
    )
    text(
        "See the [protocol fixed before scoring](science-controls.md), [score tables and input hashes](science-data/) and [reproduction scripts](../scripts/science/). SDSS, ZTF and WISE identify the background images. This experiment measures performance on those three images and synthetic time series. The 95% ranges for recovery resample whole fields and layouts in 10,000 paired draws. With just three fields, interpret them descriptively."
    )
    repetitions()
    diffuse()
    calibrations()
    hosts()
    text("## Reproduction notes")
    text(
        "All three first-choice test images were available. The analysis used the frozen settings throughout. An offline repetition reproduced all scientific scores. After the test we corrected the handling of signed sexagesimal arguments, invalid plane numbers in selections and overlap of the desktop scrollbar. We also clarified terminal counts, including the number of comparison stars retained per group. The original source hashes and a reversible patch are included. The small downloadable observing exercises are separate teaching examples. They were excluded from scoring. The catalogue study uses local data and does not measure live service uptime."
    )
    return "\n\n".join(PARTS) + "\n"


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--check", action="store_true", help="Validate both the saved data and the generated report"
    )
    args = p.parse_args()

    def sync(path, data):
        if args.check:
            if path.read_text(encoding="utf-8") != data:
                raise SystemExit(f"stale: {path.name}")
        else:
            path.write_text(data, encoding="utf-8")

    files = sorted(f for stage in ("pilot", "test") for f in (ROOT / stage).iterdir() if f.is_file())
    sync(
        ROOT / "scores.sha256",
        "".join(
            f"{hashlib.sha256(f.read_bytes()).hexdigest()}  {f.relative_to(DOCS.parent).as_posix()}\n"
            for f in files
        ),
    )
    sync(DOCS / "science-validation.md", report())
