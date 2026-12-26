"""Validate the static site's local URLs and collect optional external links."""

import sys
from pathlib import Path
from urllib.parse import unquote, urlsplit

from bs4 import BeautifulSoup

root = Path(__file__).resolve().parents[1] / "site"
pages = {
    path: BeautifulSoup(path.read_text(), "html.parser")
    for path in root.rglob("*.html")
}
external = set()
seen = set()
todo = [root / "index.html"]
while todo:
    path = todo.pop()
    if path in seen:
        continue
    seen.add(path)
    page = pages[path]
    if path.is_relative_to(root / "examples"):
        # A saved offline page made by `astrocrab view`: its own policy must refuse every request.
        csp = page.find("meta", attrs={"http-equiv": "Content-Security-Policy"})
        assert csp and "default-src 'none'" in csp["content"], path
        assert not page.select("script[src], link, iframe, form, [src^=http]"), path
        assert "http://" not in path.read_text().replace("http://www.w3.org", ""), path
        for tag in page.select("a[href]"):
            url = urlsplit(tag["href"])
            assert url.scheme == "https" and "noopener" in tag.get("rel", []), (path, url)
            external.add(url.geturl())
        continue
    ids = [tag["id"] for tag in page.select("[id]")]
    assert len(set(ids)) == len(ids), path
    assert len(page.select("main")) == len(page.select("h1")) == 1, path
    assert (
        page.html["lang"] == "en" and page.title and not page.select("img:not([alt])")
    ), path
    assert not page.select("em i, i, pre pre"), path
    for tag in page.select("[href], [src]"):
        url = urlsplit(tag.get("href") or tag["src"])
        if url.scheme:
            assert url.scheme == "https", url
            external.add(url.geturl())
            continue
        target = (path.parent / unquote(url.path)).resolve() if url.path else path
        assert target.is_relative_to(root) and target.is_file(), (path, target)
        if target in pages:
            todo.append(target)
            if url.fragment:
                assert pages[target].find(id=unquote(url.fragment)), (path, url)
assert seen == set(pages), pages.keys() - seen
# Regression: the reader page must carry every row of the downloadable CSV, in ten tables.
import csv
rows = list(csv.DictReader((root / "examples/readers/single-core-full-read.csv").open()))
readers_page = pages[root / "manual/readers.html"]
tables = [t for t in readers_page.select("table") if t.select_one("th") and t.select_one("th").get_text() == "Reader"]
cells = [[c.get_text() for c in tr.select("td")] for t in tables for tr in t.select("tbody tr")]
assert len(rows) == 102 and len(tables) == 10 and len(cells) == len(rows), (len(rows), len(tables), len(cells))
for r in rows:
    assert any(c[1:3] == [r["median_ms"], r["p95_ms"]] for c in cells), r
assert all(a["href"].split("/")[-2:][0] != "blob" or "." in a["href"].split("/")[-1]
           for a in readers_page.select('a[href*="github.com/Adrihp06/astrocrab/blob/"]')), "a folder linked with /blob/"
print(f"{len(seen)} reachable pages, {len(external)} external URLs")
if "--urls" in sys.argv:
    print(*sorted(external), sep="\n")
