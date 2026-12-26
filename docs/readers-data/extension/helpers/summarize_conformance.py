import csv, collections, sys
rows = list(csv.DictReader(open(sys.argv[1])))
ART = {"c_z_gzip2_f32_nan.fits.fz"}   # the generator's truth keeps +-inf, fpack stores NaN there: all readers agree with funpack
out = []
for op, dt in (("full", "f32"), ("full", "f64"), ("center", "f32")):
    for e in ("crabfits-1t", "cfitsio", "fits-well-1t", "gnuastro-lib"):
        R = [r for r in rows if r["engine"] == e and r["op"] == op and r["dtype"] == dt]
        img = [r for r in R if r["expect"] == "ok"]
        c = collections.Counter()
        for r in img:
            k = r["cls"] or r["status"]
            if r["case"] in ART and k == "different":
                k = "different, generator truth in doubt (all readers agree)"
            if k.startswith("exact"): k = "exact"
            if k.startswith("close"): k = "close (<=2^-22 of range)"
            c[k] += 1
        rej = [r for r in R if r["expect"] in ("reject", "no_pixels")]
        rc = collections.Counter(r["cls"] or r["status"] for r in rej)
        out.append(dict(op=op, dtype=dt, engine=e, images=len(img), **{k: v for k, v in c.items()}, expected_reject=len(rej), rejected=rc.get("rejected", 0), not_rejected=len(rej) - rc.get("rejected", 0), reject_detail="; ".join("%s %d" % kv for kv in rc.items())))
keys = []
for r in out:
    for k in r:
        if k not in keys: keys.append(k)
w = csv.DictWriter(open(sys.argv[2], "w", newline=""), fieldnames=keys, restval=0); w.writeheader(); w.writerows(out)
for r in out: print({k: v for k, v in r.items() if v not in (0, "")})
