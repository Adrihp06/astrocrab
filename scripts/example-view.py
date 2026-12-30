#!/usr/bin/env python3
"""Makes site/examples/view/sky.html from a page that `astrocrab view` wrote for site/sky.fits, adding the visible credit.

  python3 scripts/example-view.py SAVED_PAGE.html [field]

SAVED_PAGE is made with: astrocrab view site/sky.fits --catalogue FIELD.json --identify D6.json --no-open -o SAVED_PAGE.html
The credit is a plain footer outside the policy: the page's content security policy covers its script and style by hash, so a footer
changes neither. The credit applies to this example of the web image only, never to the command line or to other FITS files."""
import re, sys
from pathlib import Path

CREDIT = (
    '<footer>Image: <a href="https://www.legacysurvey.org/acknowledgment/" rel="noopener noreferrer">'
    "Legacy Surveys / D. Lang (Perimeter Institute)</a>, "
    '<a href="https://creativecommons.org/licenses/by/4.0/" rel="noopener noreferrer">CC BY 4.0</a>. '
    "Cut to 256 &times; 256 pixels from Legacy Surveys DR10, band r; the grey levels are a contrast stretch made by Astrocrab. "
    "Circles, catalogue marks and labels are annotations added by Astrocrab, not part of the image.</footer>\n"
)
src = Path(sys.argv[1]).read_text()
assert "<footer" not in src and "Content-Security-Policy" in src
page = src.replace("</main>\n", "</main>\n" + CREDIT, 1)
assert page != src
if len(sys.argv) > 2 and sys.argv[2:] != ["field"]:
    raise SystemExit("use a saved page and optionally 'field'")
name = "field.html" if len(sys.argv) == 3 else "sky.html"
out = Path(__file__).resolve().parents[1] / "site/examples/view" / name
out.write_text(page)
policy = lambda t: re.search(r'http-equiv="Content-Security-Policy" content="([^"]*)"', t).group(1)
assert policy(page) == policy(src)
print(f"wrote {out}")
