"""Convert Astrocrab detect CSV on stdin to DS9 image regions on stdout."""
import csv
import math
import sys


def convert(stream):
    rows = csv.DictReader(stream)
    if not {"x", "y", "name"}.issubset(rows.fieldnames or []):
        raise ValueError("Expected Astrocrab detect CSV with x,y,name")
    yield "# Region file format: DS9 version 4.1"
    yield "image"
    for row in rows:
        x, y = float(row["x"]), float(row["y"])
        label = row["name"] or ""
        if not (math.isfinite(x) and math.isfinite(y)
                and label.isascii() and label.isalnum()):
            raise ValueError(f"Invalid coordinate or name on line {rows.line_num}")
        yield f"circle({x},{y},8) # text={{{label}}}"


if __name__ == "__main__":
    try:
        print("\n".join(convert(sys.stdin)))
    except (ValueError, TypeError, csv.Error) as error:
        sys.exit(f"Conversion failed: {error}")
