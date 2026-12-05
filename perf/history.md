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
| 2026-12-05 | a9eb1cb | spinner | 37.4 M → 24.1 M (-35.5%) | 1.36 ms |
| 2026-12-05 | a9eb1cb | stream_long | 626.7 M → 519.6 M (-17.1%) | 16.55 ms |
| 2026-12-05 | a9eb1cb | type_in_composer | 313.7 M → 195.3 M (-37.8%) | 15.89 ms |
| 2026-12-05 | a9eb1cb | switch_thread | 2.9 G → 2.1 G (-27.9%) | 129.70 ms |
| 2026-12-05 | a9eb1cb | scroll | 312.7 M → 194.7 M (-37.7%) | 16.76 ms |
| 2026-12-05 | a9eb1cb | sidebar_2000 | 539.3 M → 381.9 M (-29.2%) | 24.36 ms |
| 2026-12-05 | 7381e4b | spinner | 24.1 M → 193.7 K (-99.2%) | 1.45 ms |
| 2026-12-05 | 7381e4b | stream_long | 519.6 M → 389.7 M (-25.0%) | 16.32 ms |
| 2026-12-05 | 7381e4b | type_in_composer | 195.3 M → 195.4 M (+0.0%) | 16.14 ms |
| 2026-12-05 | 7381e4b | switch_thread | 2.1 G → 2.1 G (+0.0%) | 142.21 ms |
| 2026-12-05 | 7381e4b | scroll | 194.7 M → 194.7 M (-0.0%) | 21.23 ms |
| 2026-12-05 | 7381e4b | sidebar_2000 | 381.9 M → 382.0 M (+0.0%) | 21.81 ms |
