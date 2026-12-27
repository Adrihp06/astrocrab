"""Verify the deployed website against a clean export of its site/ tree."""

import argparse
import concurrent.futures
import hashlib
import json
import time
from pathlib import Path
from urllib.error import URLError
from urllib.parse import quote, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

ORIGIN = "https://astrocrab.adrihp.dev"
AGENT = "Astrocrab-release-check (https://github.com/Adrihp06/astrocrab)"


def check_origin(url):
    u = urlsplit(url)
    if (u.scheme, u.netloc) != ("https", "astrocrab.adrihp.dev"):
        raise ValueError(f"unexpected redirect away from the HTTPS origin: {u.hostname}")


class SiteOnly(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        check_origin(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def verify(file, site):
    route = "/" + quote(file.relative_to(site).as_posix())
    expected = file.read_bytes()
    request = Request(ORIGIN + route, headers={"User-Agent": AGENT, "Accept-Encoding": "identity"})
    result = {"path": route, "expected_sha256": hashlib.sha256(expected).hexdigest()}
    for attempt in range(3):
        try:
            with build_opener(SiteOnly()).open(request, timeout=25) as f:
                check_origin(f.url)
                got = f.read(len(expected) + 1)
                result.update(
                    final_path=urlsplit(f.url).path,
                    code=f.status,
                    mime=f.headers.get_content_type(),
                    bytes=len(got),
                    sha256=hashlib.sha256(got).hexdigest(),
                )
            if file.suffix == ".html" and result["mime"] != "text/html":
                raise ValueError("unreadable HTML type")
            if result["code"] == 200 and got == expected:
                return dict(result, ok=True)
            reason = "content differs from the release"
        except (URLError, OSError, ValueError) as e:
            reason = str(e)
        if attempt < 2:
            time.sleep(2**attempt)
    return dict(result, ok=False, error=reason)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("site", type=Path, help="clean release site directory")
    parser.add_argument("--out", type=Path, help="new JSON report path")
    args = parser.parse_args()
    files = sorted(p for p in args.site.rglob("*") if p.is_file())
    if not (args.site / "index.html").is_file() or not (args.site / "manual" / "index.html").is_file():
        parser.error("site and manual index pages are required")
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        rows = list(pool.map(lambda p: verify(p, args.site), files))
    if args.out:
        with args.out.open("x", encoding="utf-8") as f:
            json.dump(rows, f, indent=2)
            f.write("\n")
    bad = [r for r in rows if not r["ok"]]
    print(f"{len(rows) - len(bad)}/{len(rows)} files match the export at {ORIGIN}")
    for r in bad:
        print(r["path"], r["error"])
    return int(bool(bad))


if __name__ == "__main__":
    raise SystemExit(main())
