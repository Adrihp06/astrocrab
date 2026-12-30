"""Generate the static manual from Markdown, catalogue definitions and CLI help."""

import argparse
import json
import re
import subprocess
import tomllib
from html import escape
from pathlib import Path

import markdown
from bs4 import BeautifulSoup

root = Path(__file__).resolve().parents[1]
docs = root / "docs"
src = docs / "manual"
out = root / "site/manual"
commands = json.loads((src / "commands.json").read_text())
snapshot = src / "help.json"
server_snapshot = src / "help-server.json"
repo = "https://github.com/Adrihp06/astrocrab"
VERSION = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
# Existing download and repository links must resolve on a public tag.
DEVELOPMENT = "-" in VERSION
PUBLISHED = "0.7.12" if DEVELOPMENT else VERSION
TAG = "v" + PUBLISHED


def capture(binary, release=False):
    data = {}
    if not release:
        actual = subprocess.check_output([binary, "--version"], text=True).strip()
        if actual != "astrocrab " + VERSION:
            raise ValueError(f"Expected astrocrab {VERSION}, got {actual}")
    for cmd in commands:
        args = [*cmd.split(), "help" if cmd.endswith("help") else "--help"]
        try:
            # clap uses argv[0] in Usage. Keep this stable for renamed CI builds.
            data[cmd] = subprocess.check_output(
                ["astrocrab", *args], executable=binary, text=True, stderr=subprocess.DEVNULL
            )
        except subprocess.CalledProcessError:
            if not release:
                raise
    if release:
        return data
    for parent in ("", "local", "samp"):
        section = data[parent].split("Commands:")[1].split("Options:")[0]
        names = set(re.findall(r"^  ([a-z-]+) ", section, re.MULTILINE)) - {"help"}
        expected = {
            key.split()[-1] for key in data if key and key.rpartition(" ")[0] == parent
        } - {"help"}
        assert names == expected, (parent, names, expected)
    return data


def cli(cmd):
    return "cli" + ("-" + cmd.replace(" ", "-") if cmd else "")


def md(source):
    source = (
        re.sub(r"^# [^\n]*\n", "", source, count=1)
        if source.startswith("# ")
        else source
    )
    source = source.replace("```rust,no_run", "```rust")
    return markdown.markdown(
        source, extensions=["tables", "fenced_code", "toc", "sane_lists"]
    )


groups = {
    "Start here": {
        "install": "Install & update",
        "release-notes": f"Release notes {VERSION}",
        "guide": "Guided tutorial",
        "desktop": "Desktop viewer",
        "field-guide": "Solve and explore a field",
        "view-actions": "Tools in the viewer",
        "night": "Practice with five frames",
        "view-example": "Offline view example",
        "workflow": "Observing workflows",
        "tutorial": "Practice with FITS",
        "tools": "Tools & comparison",
        "demo": "Interactive example",
    },
    "Reference": {
        "cli": "Command reference",
        "formats": "JSON & automation",
        "operations": "Configuration & errors",
        "catalogues": "Catalogue coverage",
        "answers": "Verdicts & hosts",
        "host": "Field depth & host evidence",
    },
    "Observing runs": {
        "series": "Blink, measure and save",
        "observatory": "Review a night",
        "large-images": "Large images",
        "stack": "Align and stack exposures",
        "imaging-checks": "Image processing controls",
        "restore": "Inspect fine detail",
        "investigate": "Check a candidate",
        "epochs": "Positions at image time",
        "photometry": "Differential photometry",
        "deep": "Low surface brightness",
        "deep-controls": "Joint search controls",
        "science-validation": "Recovery and false alarms",
        "science-controls": "Test protocol",
    },
    "Images & tables": {
        "solve": "Astrometric solution",
        "field": "Whole-field matches",
        "detect": "Source detection",
        "tables": "Input tables",
        "unknown": "Unexplained detections",
        "cutout": "Cutouts",
        "view": "Browser view page",
        "identify": "Identify a pixel",
        "annotate": "Annotate & export",
        "doctor": "Image doctor",
        "moving": "Moving objects",
        "compare": "Compare with a reference",
        "stamps": "Read residual cutouts",
        "interchange": "Other programs",
        "examples": "Synthetic examples",
    },
    "Local data": {
        "local-match": "Position matching",
        "known-at": "TNS history",
        "local-transits": "TESS transits",
    },
    "Technical guide": {
        "engineering": "Development & tests",
        "design": "Architecture & methods",
        "crabfits": "FITS reader",
        "readers": "Reader comparison",
        "reader-latency": "FITS timings on one CPU",
        "benchmark": "Benchmarks",
        "hosts": "Host samples",
    },
}
pages = {"index": "User manual"}
for group in groups.values():
    pages.update(group)
pages["reader-methods"] = "Reproducing the FITS timings"
pages.update({cli(c): "astrocrab " + c for c in commands if c})


def links(items):
    return " ".join(
        f'<a href="{key}.html">{escape(title)}</a>' for key, title in items.items()
    )


def menu():
    return (
        '<div class="directory">'
        + "".join(
            f"<div><h2>{title}</h2>{links(items)}</div>"
            for title, items in groups.items()
        )
        + (
            '<div><h2>Quick links</h2><a href="../index.html#tutorial">Real FITS tutorial</a><a href="operations.html#exit-codes">Exit codes</a>'
            '<a href="formats.html#lookup-schema-v4">Lookup schema</a>'
            '<a href="operations.html#network-and-privacy">Network &amp; privacy</a>'
            '<a href="operations.html#troubleshooting">Troubleshooting</a></div></div>'
        )
    )


def catalogues():
    rows = []
    definitions = []
    for path in sorted((root / "sources").glob("*.toml")):
        raw = path.read_text()
        d = tomllib.loads(raw)
        key = d["id"]
        coverage = "All sky" if d.get("all_sky") else d.get("moc", "Unspecified")
        cells = [
            d["title"],
            d["protocol"],
            coverage,
            d.get("essential", "—"),
            d.get("backup_of", "—"),
            d["radius"],
            d["error_floor"],
            d.get("seconds", 30),
            d.get("max_rows", 500),
        ]
        rows.append(
            f'<tr><th><a href="#{key}">{key}</a></th>'
            + "".join(f"<td>{escape(str(v))}</td>" for v in cells)
            + "</tr>"
        )
        definitions.append(
            f'<details id="{key}"><summary>{key} · {escape(d["title"])}</summary>'
            f'<pre><code class="language-toml">{escape(raw)}</code></pre></details>'
        )
    return f"""<p>{len(rows)} built-in sources. Coverage is the configured all-sky flag or CDS map identifier.
    Unspecified means the definition makes no footprint claim. Coverage does not guarantee depth or uptime.
    Inspect coverage_known and the status for your position. One answering member satisfies an essential group.</p>
    <p>Radius and error floor are in arcseconds. Seconds and rows are configured limits for ordinary requests.
    Fields, moving objects and local protocols can use different limits. Select an id to inspect its full definition,
    including class mappings, provenance and test positions. See <a href="operations.html#source-overrides">overrides</a>.</p>
    <table><thead><tr><th>Id</th><th>Catalogue</th><th>Protocol</th><th>Coverage</th><th>Essential</th>
    <th>Backup for</th><th>Radius</th><th>Floor</th><th>Seconds</th><th>Rows</th></tr></thead>
    <tbody>{"".join(rows)}</tbody></table><h2 id="definitions">Source definitions</h2>{"".join(definitions)}"""


def server_differences(executable, desktop):
    server = capture(executable)
    differences = {cmd: output for cmd, output in server.items() if output != desktop[cmd]}
    if set(differences) != {"", "view"} or "native window (this build)" in differences["view"]:
        raise ValueError(f"Unexpected differences in server help: {list(differences)}")
    return differences


def body(key, help_data):
    if key == "index":
        return f"""<p class="lead">Start with a FITS image, a sky position or a list of detections.
        Follow the <a href="guide.html">guided tutorial</a> or look up a command and its output.</p>
        <p>To study a sequence, <a href="night.html">practice with five exposures</a>.
        For changes in Astrocrab {VERSION}, see the <a href="release-notes.html">release notes</a>.</p>""" + menu()
    if key == "catalogues":
        return catalogues()
    if key.startswith("cli"):
        cmd = next(c for c in commands if cli(c) == key)
        alternate = json.loads(server_snapshot.read_text()).get(cmd)
        server_help = ""
        if alternate:
            server_help = (
                '<details><summary>Server build help</summary><pre><code class="language-text">'
                + escape(re.sub(r" +$", "", alternate, flags=re.MULTILINE))
                + "</code></pre></details>"
            )
        example, note = commands[cmd]
        children = {
            cli(c): c for c in commands if c and (not cmd or c.startswith(cmd + " "))
        }
        nav = '<div class="commands">' + links(children) + "</div>" if children else ""
        return (
            nav
            + md(note)
            + '<pre><code class="language-sh">'
            + escape(example)
            + '</code></pre><h2 id="help">Command help</h2><pre><code class="language-text">'
            + escape(re.sub(r" +$", "", help_data[cmd], flags=re.MULTILINE))
            + "</code></pre>"
            + server_help
        )
    if (src / (key + ".html")).exists():
        intro = ""
        if key == "tutorial":
            intro = (
                '<p>Download the <a href="../field.fits" download>synthetic field.fits</a> and open a terminal '
                "in its directory. Expect 192 × 160 pixels at one arcsecond per pixel and no date.</p>"
                "<pre><code>astrocrab image field.fits</code></pre>"
            )
        return intro + (src / (key + ".html")).read_text()
    path = {
        "hosts": docs / "hosts/README.md",
        "crabfits": root / "crabfits/README.md",
        "reader-methods": root / "scripts/reader-ab/README.md",
    }.get(key, src / (key + ".md"))
    if not path.exists():
        path = docs / path.name
    text = path.read_text()
    result = md(text)
    if key == "crabfits":
        result = (
            '<p class="notice">See the <a href="readers.html">published comparison</a> '
            'and the <a href="reader-latency.html">one-thread study of FITS reading</a>. '
            'The 8192 × 8192 table below is historical.</p>' + result
        )
    if key in {"reader-latency", "reader-methods"}:
        result = (
            '<p>These measurements compare 0.6.3 with the reader changes now available in '
            f'{VERSION}. Timings are from the development study.</p>' + result
        )
    if key == "hosts":
        for name in ["development", "test"]:
            file = f"hosts-{name}.csv"
            (out / file).write_bytes((docs / "hosts" / (name + ".csv")).read_bytes())
            result += f'<p><a download href="{file}">{name}.csv</a></p>'
    return result


def render(key, title, help_data):
    content = BeautifulSoup(body(key, help_data), "html.parser")
    for a in content.select("a[href]"):
        url = a["href"]
        if url == "https://crates.io/crates/fits-well":
            a["href"] = "https://docs.rs/fits-well"
        elif key in {"imaging-checks", "large-images", "deep-controls"} and url.startswith("imaging-data/"):
            assert re.fullmatch(r"imaging-data/[a-z0-9-]+\.json", url), url
            target = out / url
            target.parent.mkdir(exist_ok=True)
            target.write_bytes((docs / url).read_bytes())
            a["download"] = target.name
        elif key in ("solve", "field") and url == "../site/examples/field.zip":
            a["href"] = "../examples/field.zip"
        elif key in {"imaging-checks", "solve"} and url.startswith("../scripts/") and (key != "solve" or url.endswith(("solve_wise.py", "solve_many_wise.py"))):
            a.replace_with(a.get_text() + " (" + url[3:] + ")")
        elif key == "reader-latency" and url.startswith("reader-latency-data/"):
            assert re.fullmatch(r"reader-latency-data/[a-z_]+\.(csv|json)", url), url
            target = out / url
            target.parent.mkdir(exist_ok=True)
            target.write_bytes((docs / url).read_bytes())
            a["download"] = target.name
        elif key in {"reader-latency", "reader-methods"} and url in {"next-steps.md", "../readers/"}:
            # These paths refer to the current source checkout.
            code = content.new_tag("code")
            code.string = "docs/next-steps.md" if url == "next-steps.md" else "scripts/readers/"
            a.replace_with(a.get_text() + " in ", code)
        elif not url.startswith("http"):
            url, marker, fragment = url.partition("#")
            a["href"] = {
                "../crabfits": "crabfits.html",
                "view-native.md": "desktop.html",
                "manual/night.md": "night.html",
                "../site/examples/night.zip": "../examples/night.zip",
                "../scripts/science/": f"{repo}/tree/{TAG}/scripts/science",
                "science-data/": f"{repo}/tree/{TAG}/docs/science-data",
                "series-data/": f"{repo}/tree/{TAG}/docs/series-data",
                "../docs/reader-latency.md": "reader-latency.html",
                "../../docs/reader-latency.md": "reader-latency.html",
                "../scripts/reader-ab/README.md": "reader-methods.html",
                "../scripts/compare_real_nemesis.py": f"{repo}/blob/{TAG}/scripts/compare_real_nemesis.py",
                "../scripts/moving_real_nemesis.py": f"{repo}/blob/{TAG}/scripts/moving_real_nemesis.py",
                "../moving_real_nemesis.py": f"{repo}/blob/{TAG}/scripts/moving_real_nemesis.py",
                "site.md": "../sky.fits",
                "hosts": "hosts.html",
                "../scripts/transits_exact.py": repo
                + f"/blob/{TAG}/scripts/transits_exact.py",
            }.get(url, url.replace(".md", ".html")) + marker + fragment
    for i, t in enumerate(content.select("table")):
        for j, th in enumerate(t.select("thead th")):
            if not th.get_text(strip=True):
                th.string = "Field" if j == 0 else "Description"
        t.wrap(
            content.new_tag(
                "div",
                attrs={
                    "class": "scroll",
                    "tabindex": "0",
                    "role": "region",
                    "aria-label": f"{title} table {i + 1}",
                },
            )
        )
    for code in content.select("pre code"):
        if code.find(True) is None and "--" in code.get_text():
            parts = re.split(r"(?<!\S)(--?[A-Za-z][A-Za-z0-9-]*)(?=\s|$)", code.get_text())
            code.clear()
            for i, part in enumerate(parts):
                if i % 2:
                    span = content.new_tag("span", attrs={"class": "flag"})
                    span.string = part
                    code.append(span)
                elif part:
                    code.append(part)
    anchors = []
    for h in content.select("h2, h3"):
        if "id" not in h.attrs:
            h["id"] = re.sub("[^a-z0-9]+", "-", h.get_text().lower()).strip("-")
        if h.name == "h2" and key != "index":
            anchors.append(f'<a href="#{h["id"]}">{escape(h.get_text())}</a>')
    toc = (
        "<aside><strong>On this page</strong>" + "".join(anchors) + "</aside>"
        if len(anchors) > 1
        else ""
    )
    if key.startswith("cli-"):
        toc = (
            "<aside><strong>Commands</strong>"
            + links({cli(c): c for c in commands if c})
            + "</aside>"
        )
    brand = f"Astrocrab {VERSION}"
    extra = "" if key == "index" else f'<p class="edition">{brand}</p>'
    if DEVELOPMENT:
        extra = (f'<p class="edition">Astrocrab {VERSION} · '
                 '<a href="install.html#build-a-checkout">Build this checkout</a> · '
                 f'<a href="../index.html#start">Public downloads {PUBLISHED}</a></p>')
    title = escape(title)
    output = f"""<!doctype html>
<html lang="en"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} — Astrocrab manual</title>
<link rel="icon" href="../logo.svg"><link rel="stylesheet" href="../style.css">
<script defer src="../app.js"></script></head>
<body class="manual" id="top">
<a class="skip" href="#content">Skip to content</a>
<nav aria-label="Manual"><a class="brand" href="../index.html"><img src="../logo.svg" width="46" height="42" alt="">astrocrab</a>
<a href="index.html">Manual index</a><a href="cli.html">Commands</a><a href="install.html">Install</a>
<a href="{repo}">GitHub</a></nav>
<div class="layout">{toc}<main id="content">{extra}<h1>{title}</h1>
{content}
</main></div>
<footer><a href="index.html">Manual index</a><a href="../index.html">Downloads</a><a href="#top">Back to top ↑</a></footer>
</body></html>
"""
    (out / (key + ".html")).write_text(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--capture", help="update the snapshot from this development binary"
    )
    parser.add_argument(
        "--verify", help="compare complete help against this development binary"
    )
    parser.add_argument(
        "--release", help="compare against a released binary and print the differences"
    )
    parser.add_argument("--capture-server", help="capture differences for the server build")
    parser.add_argument("--verify-server", help="compare all entries with a server build")
    args = parser.parse_args()
    if args.capture:
        snapshot.write_text(json.dumps(capture(args.capture), indent=2) + "\n")
    data = json.loads(snapshot.read_text())
    if args.verify:
        assert data == capture(args.verify), "Development help has changed"
    if args.capture_server:
        delta = server_differences(args.capture_server, data)
        server_snapshot.write_text(json.dumps(delta, indent=2) + "\n")
    if args.verify_server:
        saved = json.loads(server_snapshot.read_text())
        assert saved == server_differences(args.verify_server, data), "Server help has changed"
    if args.release:
        public = capture(args.release, True)
        print("new since public:", ", ".join(c for c in data if c not in public))
        print("changed since public:", ", ".join(c for c in public if public[c] != data[c]))
    out.mkdir(exist_ok=True)
    for key, title in pages.items():
        render(key, title, data)
    print(f"{len(pages)} pages, {len(data)} CLI entries")
