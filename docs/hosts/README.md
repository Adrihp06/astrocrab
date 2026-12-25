# Supernovae used to measure the host galaxy

RA, Dec, name and error (degrees and arcseconds) of supernovae from the Asiago catalogue, one for each galaxy, moved by a random
error of 0.5" per axis. No galaxy is in both lists.

- `development.csv`: 265, seed 1054, all that serve out of 600 random rows. The 80 of earlier versions come from the same draw.
  Rules are chosen here.
- `test.csv`: 300, seed 1987, out of 720 rows, without the galaxies of the first list. Written down before asking any archive
  about it, and scored only once, with the rule already fixed (25 December 2026). It is spent: a new rule needs new ones.

```sh
python3 scripts/benchmark.py hosts dev.json dev.csv 1054 600
python3 scripts/benchmark.py hosts test.json test.csv 1987 720 dev.json
```

265 and 300 are enough to tell 90% from 95%: that takes some 240.
