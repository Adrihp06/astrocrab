Values only, no paths, no hashes. Variant A / B meaning is per file:

* `low_load_*_new_vs_reuse_*.csv`: A = read into a new vector, B = read into a reused vector (same build); `wall_ns`, thread CPU `cpu_ns`,
  minor faults, involuntary context switches, load average, peak RSS of the process; `rep` 0 is the first read of each process.
* `moving_whole_command_*.csv`: A = build before the change, B = build with the change; whole process of `astrocrab moving`
  on four real WISE W2 frames, seconds, user/system CPU, peak RSS KiB (`wait4`), minor faults.
* `moving_animation_peak_rss.csv`: peak RSS KiB of `moving --animation` on the same four frames, A before / B after the change.
* `moving_three_builds_*.csv`: three builds in rotating order, one process per row. A = before the change, B = reuse of the pixel vector kept until the end
  of the command (first version of the change, superseded), C = reuse with the vector released right after the exposures are read (final).
  `same_report` is 1 when the report, without its timing fields, equals the first run of A (NA for the first round, which defines it). The first CSV is
  the command without animation (CPU 12), the second with `--animation` (CPU 14). `moving_animation_peak_rss.csv` is the earlier 5-run trial of A and B.
