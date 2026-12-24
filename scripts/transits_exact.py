#!/usr/bin/env python3
"""Phase differences with exact decimals, apart from the Rust code: writes tests/samples/transits_exact.csv.

Every number is a decimal text and nothing is rounded until the end. The step and the errors follow
docs/local-transits.md. Same output every time.
"""
import csv
import random
import sys
from decimal import ROUND_HALF_EVEN, Decimal as D, getcontext

getcontext().prec = 60
rng = random.Random(20261224)


def number(low, high, digits):
    return D(rng.randrange(int(low * 10**digits), int(high * 10**digits))).scaleb(-digits)


out = csv.writer(sys.stdout, lineterminator="\n")
out.writerow(
    "period period_error bjd bjd_error seen_period seen_btjd seen_error ratio cycles difference error relative".split()
)
for n in range(300):
    ratio = (D(1), D("0.5"), D(2))[n % 3]
    period = number(1, 400, 9) if n % 2 else number(1, 10, 9)
    bjd, seen = number(2454900, 2461000, 8), number(1300, 4100, 8)
    period_error = number(0, 1, 9) / 10**6 + D("1e-9")
    bjd_error, seen_error = number(0, 1, 6) / 100 + D("1e-6"), number(0, 1, 6) / 100 + D("1e-6")
    seen_period = (period * ratio * (1 + number(0, 1, 6) / 100 - D("0.005"))).quantize(D("1e-9"))
    step = period * min(ratio, 1)
    apart = seen - (bjd - 2457000)
    steps = (apart / step).to_integral_value(ROUND_HALF_EVEN)
    cycles = steps * min(ratio, 1)
    error = (bjd_error**2 + seen_error**2 + (cycles * period_error) ** 2).sqrt()
    relative = seen_period / (period * ratio) - 1
    given = [period, period_error, bjd, bjd_error, seen_period, seen, seen_error, ratio, cycles]
    out.writerow([f"{x:f}" for x in given] + [f"{x:.15f}" for x in (apart - steps * step, error, relative)])
