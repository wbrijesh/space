# Performance history

Every change to `perf/baseline.json` (`just perf-baseline`), newest last: foreground instructions
per iteration before → after, and the frame's draw p99 on the machine it was recorded on.

| Date | Commit | Scenario | Instructions | Draw p99 |
|---|---|---|---|---|
| 2026-12-05 | e667e8b | spinner | — → 37.4 M (new) | 2.05 ms |
| 2026-12-05 | e667e8b | stream_long | — → 626.7 M (new) | 24.00 ms |
| 2026-12-05 | e667e8b | type_in_composer | — → 313.7 M (new) | 21.87 ms |
| 2026-12-05 | e667e8b | switch_thread | — → 2.9 G (new) | 148.64 ms |
| 2026-12-05 | e667e8b | scroll | — → 312.7 M (new) | 28.59 ms |
| 2026-12-05 | e667e8b | sidebar_2000 | — → 539.3 M (new) | 31.54 ms |
