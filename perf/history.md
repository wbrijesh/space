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
| 2026-12-05 | c862488 | spinner | 193.7 K → 233.6 K (+20.6%) | 0.41 ms · accepted: spinner: its fixture now shows a running command (it showed a reply revealing); with the split the sidebar's stepped dots re-render the sidebar, which is next. sidebar_2000: the regions observing the app add a render on a full refresh; the sidebar's list is next |
| 2026-12-05 | c862488 | stream_long | 389.7 M → 15.7 M (-96.0%) | 2.98 ms |
| 2026-12-05 | c862488 | type_in_composer | 195.4 M → 14.9 M (-92.4%) | 0.50 ms |
| 2026-12-05 | c862488 | switch_thread | 2.1 G → 452.7 M (-78.1%) | 15.46 ms |
| 2026-12-05 | c862488 | scroll | 194.7 M → 11.5 M (-94.1%) | 0.68 ms |
| 2026-12-05 | c862488 | sidebar_2000 | 382.0 M → 393.9 M (+3.1%) | 24.53 ms · accepted: spinner: its fixture now shows a running command (it showed a reply revealing); with the split the sidebar's stepped dots re-render the sidebar, which is next. sidebar_2000: the regions observing the app add a render on a full refresh; the sidebar's list is next |
| 2026-12-05 | 667581a | spinner | 233.6 K → 6.4 M (+2643.3%) | 0.39 ms · accepted: the baseline is now recorded with the gate's quick settings (GPUI's reports count warm-up iterations, so the full-run baseline read lower) |
| 2026-12-05 | 667581a | stream_long | 15.7 M → 17.2 M (+9.9%) | 3.03 ms · accepted: the baseline is now recorded with the gate's quick settings (GPUI's reports count warm-up iterations, so the full-run baseline read lower) |
| 2026-12-05 | 667581a | type_in_composer | 14.9 M → 15.4 M (+3.8%) | 0.55 ms · accepted: the baseline is now recorded with the gate's quick settings (GPUI's reports count warm-up iterations, so the full-run baseline read lower) |
| 2026-12-05 | 667581a | switch_thread | 452.7 M → 427.0 M (-5.7%) | 15.79 ms |
| 2026-12-05 | 667581a | scroll | 11.5 M → 10.3 M (-10.5%) | 0.58 ms |
| 2026-12-05 | 667581a | sidebar_2000 | 393.9 M → 192.5 M (-51.1%) | 8.65 ms |
| 2026-12-05 | bf26276 | spinner | 6.4 M → 6.4 M (-0.1%) | 0.39 ms |
| 2026-12-05 | bf26276 | stream_long | 17.2 M → 17.5 M (+1.3%) | 2.96 ms |
| 2026-12-05 | bf26276 | type_in_composer | 15.4 M → 15.4 M (+0.1%) | 0.44 ms |
| 2026-12-05 | bf26276 | switch_thread | 427.0 M → 423.4 M (-0.8%) | 15.52 ms |
| 2026-12-05 | bf26276 | scroll | 10.3 M → 10.0 M (-2.7%) | 0.61 ms |
| 2026-12-05 | bf26276 | sidebar_2000 | 192.5 M → 37.1 M (-80.7%) | 1.65 ms |
| 2026-12-05 | b42760a | idle | — → 1.6 K (new) | — |
| 2026-12-05 | b42760a | spinner | 6.4 M → 5.7 K (-99.9%) | 0.50 ms |
| 2026-12-05 | b42760a | stream_long | 17.5 M → 16.2 M (-7.4%) | 3.02 ms |
| 2026-12-05 | b42760a | type_in_composer | 15.4 M → 5.5 M (-64.6%) | 0.89 ms |
| 2026-12-05 | b42760a | switch_thread | 423.4 M → 290.2 M (-31.4%) | 33.08 ms |
| 2026-12-05 | b42760a | scroll | 10.0 M → 12.0 M (+19.6%) | 4.69 ms · accepted: scroll: the step now scrolls as the wheel does (the list moves, the transcript region is notified); it used to hold the view above the bottom and notify the whole app |
| 2026-12-05 | b42760a | sidebar_2000 | 37.1 M → 36.3 M (-2.1%) | 7.32 ms |
| 2026-12-06 | 4e5d590 | idle | 1.6 K → 1.6 K (-0.1%) | — |
| 2026-12-06 | 4e5d590 | spinner | 5.7 K → 5.7 K (+0.0%) | 0.45 ms |
| 2026-12-06 | 4e5d590 | stream_long | 16.2 M → 30.0 M (+85.7%) | 2.43 ms · accepted: stream_long: the clock now steps one 120 Hz frame per iteration (deterministic); it followed the wall clock, which revealed less text per frame and varied by about 5% between runs |
| 2026-12-06 | 4e5d590 | type_in_composer | 5.5 M → 5.5 M (-0.0%) | 0.95 ms |
| 2026-12-06 | 4e5d590 | switch_thread | 290.2 M → 290.4 M (+0.0%) | 31.95 ms |
| 2026-12-06 | 4e5d590 | scroll | 12.0 M → 12.0 M (-0.0%) | 4.91 ms |
| 2026-12-06 | 4e5d590 | sidebar_2000 | 36.3 M → 36.3 M (-0.0%) | 7.38 ms |
| 2026-12-06 | 990f283 | idle | 1.6 K → 1.6 K (+0.1%) | — |
| 2026-12-06 | 990f283 | spinner | 5.7 K → 5.7 K (+0.0%) | 0.41 ms |
| 2026-12-06 | 990f283 | dots_step | — → 6.4 M (new) | 1.53 ms |
| 2026-12-06 | 990f283 | stream_long | 30.0 M → 29.8 M (-0.8%) | 2.53 ms |
| 2026-12-06 | 990f283 | type_in_composer | 5.5 M → 5.5 M (-0.0%) | 1.01 ms |
| 2026-12-06 | 990f283 | switch_thread | 290.4 M → 290.4 M (+0.0%) | 31.21 ms |
| 2026-12-06 | 990f283 | scroll | 12.0 M → 12.0 M (+0.2%) | 4.75 ms |
| 2026-12-06 | 990f283 | sidebar_2000 | 36.3 M → 36.3 M (+0.0%) | 7.46 ms |
| 2026-12-06 | 334069c | idle | 1.6 K → 1.6 K (-0.1%) | — |
| 2026-12-06 | 334069c | spinner | 5.7 K → 5.7 K (-0.0%) | 0.41 ms |
| 2026-12-06 | 334069c | dots_step | 6.4 M → 6.4 M (-0.0%) | 1.65 ms |
| 2026-12-06 | 334069c | stream_long | 29.8 M → 30.1 M (+1.2%) | 2.25 ms |
| 2026-12-06 | 334069c | type_in_composer | 5.5 M → 5.5 M (+0.1%) | 1.01 ms |
| 2026-12-06 | 334069c | switch_thread | 290.4 M → 290.6 M (+0.1%) | 31.36 ms |
| 2026-12-06 | 334069c | scroll | 12.0 M → 12.0 M (+0.0%) | 4.39 ms |
| 2026-12-06 | 334069c | sidebar_2000 | 36.3 M → 36.3 M (+0.0%) | 6.77 ms |
| 2026-12-06 | 7ef1203 | idle | 1.6 K → 1.6 K (+0.1%) | — |
| 2026-12-06 | 7ef1203 | spinner | 5.7 K → 5.7 K (-0.0%) | — |
| 2026-12-06 | 7ef1203 | dots_step | 6.4 M → 6.4 M (+0.2%) | 2.25 ms |
| 2026-12-06 | 7ef1203 | stream_long | 30.1 M → 30.4 M (+0.9%) | 2.25 ms |
| 2026-12-06 | 7ef1203 | type_in_composer | 5.5 M → 5.5 M (-0.1%) | 1.56 ms |
| 2026-12-06 | 7ef1203 | switch_thread | 290.6 M → 291.0 M (+0.1%) | 39.58 ms |
| 2026-12-06 | 7ef1203 | scroll | 12.0 M → 11.1 M (-7.2%) | 4.27 ms |
| 2026-12-06 | 7ef1203 | sidebar_2000 | 36.3 M → 36.5 M (+0.4%) | 8.97 ms |
| 2026-12-06 | 5a43ef5 | idle | 1.6 K → 1.6 K (+0.0%) | — |
| 2026-12-06 | 5a43ef5 | spinner | 5.7 K → 5.7 K (+0.0%) | — |
| 2026-12-06 | 5a43ef5 | dots_step | 6.4 M → 6.3 M (-0.8%) | 1.34 ms |
| 2026-12-06 | 5a43ef5 | stream_long | 30.4 M → 30.3 M (-0.4%) | 2.22 ms |
| 2026-12-06 | 5a43ef5 | type_in_composer | 5.5 M → 5.4 M (-0.5%) | 0.98 ms |
| 2026-12-06 | 5a43ef5 | switch_thread | 291.0 M → 291.1 M (+0.1%) | 32.52 ms |
| 2026-12-06 | 5a43ef5 | scroll | 11.1 M → 11.1 M (-0.1%) | 2.94 ms |
| 2026-12-06 | 5a43ef5 | sidebar_2000 | 36.5 M → 11.8 M (-67.7%) | 4.73 ms |
| 2026-12-06 | 4fce734 | idle | 1.6 K → 1.6 K (-0.1%) | — |
| 2026-12-06 | 4fce734 | spinner | 5.7 K → 5.7 K (+0.3%) | — |
| 2026-12-06 | 4fce734 | dots_step | 6.3 M → 6.3 M (+0.2%) | 2.15 ms |
| 2026-12-06 | 4fce734 | stream_long | 30.3 M → 30.3 M (+0.1%) | 2.22 ms |
| 2026-12-06 | 4fce734 | type_in_composer | 5.4 M → 5.4 M (+0.0%) | 1.42 ms |
| 2026-12-06 | 4fce734 | switch_thread | 291.1 M → 58.9 M (-79.8%) | 13.29 ms |
| 2026-12-06 | 4fce734 | open_thread | — → 282.7 M (new) | 39.55 ms |
| 2026-12-06 | 4fce734 | scroll | 11.1 M → 11.1 M (-0.1%) | 5.41 ms |
| 2026-12-06 | 4fce734 | sidebar_2000 | 11.8 M → 11.9 M (+0.6%) | 6.49 ms |
| 2026-12-06 | 0e5af92 | idle | 1.6 K → 1.6 K (+0.0%) | — |
| 2026-12-06 | 0e5af92 | spinner | 5.7 K → 5.7 K (-0.2%) | 0.46 ms |
| 2026-12-06 | 0e5af92 | dots_step | 6.3 M → 6.3 M (-0.1%) | 0.95 ms |
| 2026-12-06 | 0e5af92 | stream_long | 30.3 M → 23.6 M (-22.3%) | 0.84 ms |
| 2026-12-06 | 0e5af92 | type_in_composer | 5.4 M → 5.4 M (+0.1%) | 0.50 ms |
| 2026-12-06 | 0e5af92 | switch_thread | 58.9 M → 58.6 M (-0.5%) | 13.11 ms |
| 2026-12-06 | 0e5af92 | open_thread | 282.7 M → 281.6 M (-0.4%) | 27.23 ms |
| 2026-12-06 | 0e5af92 | scroll | 11.1 M → 11.1 M (+0.1%) | 1.78 ms |
| 2026-12-06 | 0e5af92 | sidebar_2000 | 11.9 M → 11.8 M (-0.8%) | 4.58 ms |
| 2026-12-06 | a7157ab | idle | 1.6 K → 1.6 K (-0.1%) | — |
| 2026-12-06 | a7157ab | spinner | 5.7 K → 5.7 K (+0.0%) | 0.44 ms |
| 2026-12-06 | a7157ab | dots_step | 6.3 M → 6.4 M (+0.4%) | 0.77 ms |
| 2026-12-06 | a7157ab | stream_long | 23.6 M → 19.6 M (-16.9%) | 0.55 ms |
| 2026-12-06 | a7157ab | type_in_composer | 5.4 M → 4.4 M (-18.2%) | 0.47 ms |
| 2026-12-06 | a7157ab | switch_thread | 58.6 M → 46.8 M (-20.1%) | 10.70 ms |
| 2026-12-06 | a7157ab | open_thread | 281.6 M → 268.9 M (-4.5%) | 26.49 ms |
| 2026-12-06 | a7157ab | scroll | 11.1 M → 11.1 M (-0.3%) | 1.90 ms |
| 2026-12-06 | a7157ab | sidebar_2000 | 11.8 M → 11.8 M (+0.1%) | 4.39 ms |
| 2026-12-06 | 9c7cea2 | idle | 1.6 K → 1.6 K (+0.1%) | — |
| 2026-12-06 | 9c7cea2 | spinner | 5.7 K → 5.7 K (-0.1%) | 0.52 ms |
| 2026-12-06 | 9c7cea2 | dots_step | 6.4 M → 6.4 M (+0.0%) | 0.97 ms |
| 2026-12-06 | 9c7cea2 | stream_long | 19.6 M → 19.5 M (-0.4%) | 0.55 ms |
| 2026-12-06 | 9c7cea2 | type_in_composer | 4.4 M → 4.4 M (+0.0%) | 0.88 ms |
| 2026-12-06 | 9c7cea2 | switch_thread | 46.8 M → 46.7 M (-0.2%) | 10.89 ms |
| 2026-12-06 | 9c7cea2 | open_thread | 268.9 M → 63.6 M (-76.3%) | 11.19 ms |
| 2026-12-06 | 9c7cea2 | scroll | 11.1 M → 11.0 M (-1.0%) | 1.76 ms |
| 2026-12-06 | 9c7cea2 | sidebar_2000 | 11.8 M → 11.8 M (+0.1%) | 4.27 ms |
