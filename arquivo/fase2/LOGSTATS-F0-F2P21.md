# Frame-time composition: GPU queue vs CPU (logs A = run-belobug-f0, B = run-belobug-f2-p21)

Script: `<user dir>` (single pass, python -I, decodes UTF-16, strips ANSI, joins the wrapped continuation lines of each tracing message). Raw tables: `...\scratchpad\logstats_tables.md` (also appended below).

## How to read the data (facts from source `host.rs`, verified against the logs)
- Per-frame blocks are written every 1 s (each = mean per frame over that 1 s). The `N fps, X ms/frame (...)` line is written only every ~5 s (A: 165 lines, B: 77 lines), in the same `meter_lines` call as one of the 1 s blocks. I paired each fps line to the block within 0.5 s (165/165 and 77/77 pairs; consistency check: 100*(1-idle/ms) reproduces the reported busy% within +-0.4 pt).
- fps-line fields: `(cpu preparing: copies .. ms, textures .. ms; gpu on the GPU; back copying back ..)`. cpu = SUBMISSION_US[0] (ms preparing submissions, submit thread), gpu = SUBMISSION_US[1] = **time the submit thread WAITED for the card**, not GPU execution. It equals `the submitting thread stood waiting for the card X ms` in the card-clock line and `ms waiting for the card in them` in the settles line and `lists in the air X ms` (the same number in the fps line, clock line and settles line; the `lists in the air` ms is the same or up to ~1 ms lower because other settle classes are tiny). prep + wait are additive (ms - prep - wait is positive even at p10).
- Card clock line: `nothing of ours queued X ms (the card about N% busy by this count)`. busy% = 100*(1 - idle/ms_frame) = fraction of the frame with at least one of OUR lists in the card's queue (an upper bound on real GPU execution; says nothing about how fast the card drains it). `Y ms of that while the submitting thread was working (the card idle behind us)` = idle time while CPU side was busy.
- `settled for ... 48 lists in the air 4.8` : 48 is the in-flight limit, 4.8 = settles per frame caused by hitting it; the ms variant is the matching wait. So the submit thread blocks ~4-8 times per frame (~10 ms each) because the queue is full (48 lists).
- `texture refreshes per frame, all threads` is only written when all >= 1.0 ms; absent blocks therefore mean < 1 ms (n shown in tables = blocks with the line; n_blocks gives total blocks).
- Windows: (i) t >= first+60 s; (ii) fps lines 5.0-5.6 and blocks exactly paired (A n=9 fps lines/9 blocks, B n=8/8 - SMALL samples); (ii-b) blocks whose nearest fps line (<=2.6 s) is 5.0-5.6 (A n=44 blocks, B n=40; approximate); (iv) slow part only (nearest fps line < 15, drops the 30 fps vsync-capped city/loading period; this is my addition); (iii) phases of A from f0-phases.csv (ready+20 s .. end; n=28-29 fps lines, 137-143 blocks each). No phase file for B.
- AMBIGUITY: early in A (city, 30.0 fps, 33.3 ms, cpu 0.2 ms; until ~01:26:38) the card-clock `idle` can exceed the frame time (example: idle 630.3 ms, 0% busy, i.e. clamped), so the counters are not consistent with the frame there. Those blocks are partly inside window (i); windows (ii), (ii-b), (iii) and (iv) are not affected by them. Use those for decisions.

## Answer in one paragraph
Neither pure CPU nor pure GPU: in the 5.0-5.6 fps windows (frame ~188 ms) the submit thread spends ~98 ms (52%) preparing submissions and **43 ms (23%) blocked on a full queue (48 lists in the air)**, ~36 ms (19%) elsewhere; the card has "something of ours queued" 69-74% of the frame, i.e. it sits with an EMPTY queue 26-31% of the frame (~63 ms exact / 42 ms approx), and ~87-90% of that idle is while the submit thread is working (card starved behind CPU work). The relay (copy-back) thread waits ~105 ms/frame for the card with nothing to land. So a ~70% busy queue + 23% CPU stalls on queue-full means the pipeline alternates (queue fills -> CPU waits -> queue drains -> CPU refills): both sides limit. Scene decides the balance (A phases): phase 4 (9.5k draws, 4.1 fps, 244 ms) is GPU-queue bound: card 91% busy, submit thread stood waiting 142 ms = 60% of the frame, cpu preparing only 57 ms (23%); phases 1-3 (3.6k-7.6k draws, 4.4-8.4 fps) are CPU-heavier: prep 70-98 ms = 46-54% of frame, wait 22-63 ms (17-32%), card busy 68-76%. Biggest CPU buckets in the fps line: preparing 57-98 ms (of which copies ~19-37 ms, textures ~4-10 ms median; textures spikes to 100-220 ms at p90 in phases 1-2), heap sync ~18-29 ms (all threads), heap comparing ~7.5-12 ms, copy-back thread landing ~26-41 ms.

## Key numbers, median [p10-p90] (n in brackets), ms per frame unless noted

### File A, windows
| metric | (i) whole, t>=60s | (ii) 5.0-5.6 exact (n=9) | (ii-b) 5.0-5.6 approx | (iv) slow only | ph1 0MB | ph2 1GB | ph3 2GB | ph4 0MB |
|---|---|---|---|---|---|---|---|---|
| fps | 4.8 [2.6-11.4] (157) | 5.3 [5.0-5.5] | same 9 lines | 4.5 [2.2-9.3] (142) | 4.4 (29) | 5.0 (29) | 8.4 (29) | 4.1 (28) |
| ms/frame | 210 [89-392] | 188.5 [181-200] | same | 221 [108-450] | 228 | 200 | 120 | 244 |
| cpu preparing | 72.9 [35-195] | 98.5 [64-127] | same | 76 [54-220] | 98.5 | 84.9 | 69.7 | 56.6 |
| of it copies / textures | 26.6 / 5.3 | 27.0 / 6.8 | | 28.9 / 5.9 | 37.2 / 10.4 | 33.8 / 6.8 | 27.1 / 4.1 | 18.5 / 5.3 |
| "on the GPU" = submit-thread wait for card | 46.6 [0.6-144] | 43.0 [19-82] | 49.4 [21-84] (44) | 54 [17-147] | 47.0 | 55.1 | 22.1 | 142.0 |
| copying back (relay) | 12.7 | 12.1 | | 13.2 | 13.0 | 13.4 | 14.7 | 11.7 |
| frame - prep - wait | 33.7 | 36.1 | | 36.0 | 43.3 | 33.7 | 35.4 | 40.7 |
| prep / frame % | 41 | 53 | | 46 | 51 | 46 | 54 | 23 |
| wait / frame % | 23 | 23 | | 26 | 23 | 32 | 17 | 60 |
| draws/frame | 6821 | 5195 | | 6956 | 7111 | 7564 | 3562 | 9484 |
| card idle (nothing queued) | 35.8 [16-205] (762) | 62.6 [35-107] (9) | 42.4 [18-115] (44) | 39.9 [15-211] (673) | 53.9 | 44.9 | 43.1 | 21.7 |
| card busy % | 73 [10-92] | 69 [44-82] | 74 [42-85] | 76 [37-92] | 72 | 76 | 68 | 91 |
| idle while submit thread working | 28.6 | 45.3 | 32.7 | 31.6 | 42.4 | 34.0 | 30.1 | 20.1 |
| stood waiting for card (clock line) | 49.8 | 43.0 | 49.4 | 57.7 | 56.8 | 62.8 | 20.3 | 144.8 |
| settles/frame (lists in the air count) | 4.8 | 4.0 | 4.75 | 5.2 | 5.0 | 6.2 | 4.0 | 7.8-8.0 |
| lists-in-air wait ms | 49.6 | 43.0 | 49.4 | 57.4 | 56.8 | 62.6 | 20.3 | 143.5 |
| texture refreshes all threads (lines >=1 ms) | 8.8 [5-142] (713/762) | 11.6 | 10.0 | 9.1 | 16.9 [6.8-620] | 10.8 [6-180] | 6.5 | 7.4 |
| of which waiting for title memory to hold still | 0.7 [0-126] | 2.9 | 0.75 | 0.8 | 3.2 [0.2-616] | 0.8 [0-176] | 0.3 | 0.2 |
| of which asking write watch | 2.2 | 2.1 | 2.3 | 2.2 | 3.0 | 2.5 | 1.8 | 2.1 |
| relay thread waited card, nothing to land | 106 [5-194] | 105 | 103 | 113 | 115 | 114 | 61 | 191 |
| relay thread landing | 29 | 27 | 28 | 31 | 41 | 33 | 26 | 31 |
| heap sync (all threads) | 23.2 | 25.4 | 25.3 | 24.1 | 28.7 | 27.2 | 24.2 | 18.5 |
| heap jobs comparing | 9.3 | 10.3 | 10.3 | 9.6 | 12.4 | 12.0 | 9.5 | 7.5 |
| send-own taking out of CPU sides | 1.2 | 1.0 | 1.3 | 1.4 | 0.9 | 1.6 | 1.7 | 4.3 |
| land merging others | 7.4 | 7.4 | 7.4 | 7.5 | 8.1 | 7.6 | 7.7 | 6.9 |
| finding copies in lists' refreshes | 1.0 | 0.95 | 1.0 | 1.0 | 1.0 | 1.1 | 0.9 | 1.1 |

### File B, windows (no phase file)
| metric | (i) whole t>=60s (fps n=69; blocks 334) | (ii) 5.0-5.6 exact (n=8) | (ii-b) approx (blocks 40) | (iv) slow only (fps n=52; blocks 245) |
|---|---|---|---|---|
| fps | 5.1 [2.4-30.0] | 5.3 [5.07-5.43] | same 8 lines | 4.55 [2.1-6.6] |
| ms/frame | 198 [33-420] | 188.4 [183-198] | | 220 [153-467] |
| cpu preparing | 70.4 [0.3-252] | 79.2 [51-101] | | 76.7 [50-317] |
| copies / textures | 28.4 / 5.4 | 41.5 / 6.3 | | 35.5 / 7.3 |
| "on the GPU" (submit wait) | 66.6 [0-127] | 83.6 [58-121] | 82.6 [47-117] | 83.6 [28-130] |
| copying back | 17.2 | 19.7 | | 17.8 |
| frame - prep - wait | 30.3 | 24.8 | | 27.8 |
| prep / frame % | 34 | 41 | | 42 |
| wait / frame % | 32 | 45 | | 39 |
| draws/frame | 7012 | 7492 | | 7610 |
| card idle | 34.2 [23-154] | 39.3 [25-61] | 35.3 [20-76] | 44.3 [21-191] |
| card busy % | 68.5 [3-86] | 78.5 [68-87] | 80 [64-89] | 75 [45-87] |
| idle while submit thread working | 25.9 | 27.9 | 27.3 | 33.8 |
| stood waiting for card (clock) | 66.6 | 83.6 | 82.6 | 81.5 |
| settles/frame (lists in the air count) | 5.5 | 6.05 | 6.2 | 6.0 |
| lists-in-air wait ms | 66.6 | 83.6 | 82.6 | 81.4 |
| texture refreshes all threads (lines >=1 ms) | 10.4 [4.9-52] (269/334) | 9.2 | 9.2 | 10.8 [5-52] |
| of which title-memory hold still | 1.1 | 1.35 | 0.9 | 1.1 |
| relay thread waited card, nothing to land | 108 | 114 | 111 | 118 |
| relay thread landing | 33.8 | 34.5 | 35.0 | 37.1 |
| heap sync (all threads) | 22.9 | 24.9 | 24.5 | 25.2 |
| heap jobs comparing | 9.3 | 12.0 | 11.3 | 11.8 |
| send-own CPU | 2.4 | 2.5 | 2.45 | 2.45 |
| land merging others | 2.2 | 2.75 | 2.6 | 2.4 |

B vs A at the same fps (5.0-5.6): B (P2.1 run) has a LARGER submit-thread wait (83.6 vs 43.0 ms; 45% vs 23% of frame), smaller cpu preparing (79 vs 98.5 ms; 41% vs 53%) and a higher busy% (78.5 vs 69), i.e. the same ~188 ms frame is shifted toward the card-queue side. Caveat: n=8-9 fps lines per window, and the two runs are different scenes (draws 7.5k vs 5.2k).

### Presence checks (both files)
- `texture refreshes per frame, all threads: X ms, of them ...` EXISTS: A 722 lines (713 in window (i)), B 286 lines. Written only when X >= 1.0 ms. Sub-parts in windows above.
- `texture refreshes that did not wait for title memory to hold still`: absent (count 0) in both.
- 'preparing' = the fps line only (A 165, B 77). Other lines with refresh/detile/prepar: only the texture-refresh line and `finding copies in the lists' refreshes` (0.8-1.1 ms).
- Absent (count 0) in BOTH files (release build, no diagnostics): GPU_TIMING / gpu timing / per-shader GPU ms; `list calls`; `outside our spans`; `bind: tables`; CPU `ms user`/`ms kernel` per thread; `recording per frame`; `by thread`; methodstat. So no CPU-per-thread, list-call, bind or per-shader GPU data exists in these logs.
- `process memory` lines exist (A 87, B 41; every ~10 s; fields process_private_mb, working_set_mb, page_faults_*), not a time composition.
- Other per-frame ms lines present (all-threads CPU time, not additive with the frame): heap sync 18-29 ms, heap comparing 7.5-12 ms, relay landing 26-41 ms + relay waiting 61-190 ms, send-own 1-4 ms, land merge 7-8 ms (A) / 2.4 (B), finding copies ~1 ms.

---
# Appendix: full generated tables (catalogue of families with count + example, per-window medians for every parsed field, presence checks)


# FILE A (run-belobug-f0.log)

entries (tracing messages, continuation lines joined): 37172; span 01:23:48 UTC -> 01:39:19 UTC (931 s)

## 1. Catalogue of periodic families (keywords: per frame / fps / stood waiting / lists in the air / card+busy / process memory)

| count | first-last UTC | family (target: first 70 chars, numbers masked) | example (<=400 chars) |
|---|---|---|---|
| 87 | 01:24:03-01:39:16 | `vram: process memory (private commit, resident, page faults since the last l` | `2026-12-05T01:24:03.378817Z process memory (private commit, resident, page faults since the last line) process_private_mb=4463 working_set_mb=1986 page_faults_total=644594 page_faults_interval=644594 page_faults_per_s="633196" non_local_used_mb=586 uptime_s=1` |
| 805 | 01:24:05-01:39:19 | `host: indirect mesh dispatches: the largest group count asked for # (run: at` | `2026-12-05T01:24:05.277314Z indirect mesh dispatches: the largest group count asked for 0 (run: at most 65535), 0 groups asked per frame; at most 0 groups in one dispatch, 0 groups per frame past the output buffer and not drawn (16 MiB, VICTORY_MESH_INDIRECT_MB); 0.00 indirect records a frame ran empty for want of their list's budget (2^27), the largest cost of one 0 (0: under 2^22); 0.0 passes a ` |
| 805 | 01:24:05-01:39:19 | `descriptor: the heaps' records' jobs per frame (VICTORY_SYNC_FINE=# VICTORY_SYNC_I` | `2026-12-05T01:24:05.277369Z the heaps' records' jobs per frame (VICTORY_SYNC_FINE=0, VICTORY_SYNC_IN_PLACE=1): on all threads 0.00 ms reading pages, 7.59 comparing (in place: reading too), 0.51 sorting out; writes of slots 43 leaving the spans alone (VICTORY_SPANS_QUICK), 31 under their lock; 0 pages read in place not all there` |
| 805 | 01:24:05-01:39:19 | `descriptor: descriptor records the title copied into its heap as bytes (VICTORY_HE` | `2026-12-05T01:24:05.295366Z descriptor records the title copied into its heap as bytes (VICTORY_HEAP_SYNC=0: not looked for): per frame 205.0 changed heap pages, 419840 slots looked at, 21.3 whose record was new and was mirrored, 0.7 new ones of draws' tables left to the draws, 26.3 that waited for a draw first, 19.17 ms (14.86 ms waited for); of the mirrored 109189 no views (with those of slots t` |
| 805 | 01:24:05-01:39:19 | `host: submissions sent ahead per frame: # in # settles (# flights each time)` | `2026-12-05T01:24:05.295380Z submissions sent ahead per frame: 7.0 in 0.0 settles (0.0 flights each time), 0.0 ms waiting for the card in them; settled for: a synchronous submission or present 0.0, the card had run them 0.0, a wait for a memory value 0.0, title memory changed under shader writes 0.0, title memory read 0.0 (by a buffer copy 0.0, a fill of upload memory 0.0, a texture 0.0), a step of` |
| 805 | 01:24:05-01:39:19 | `host: of the waiting for the card in settles, per frame, by what settled: a ` | `2026-12-05T01:24:05.295390Z of the waiting for the card in settles, per frame, by what settled: a synchronous submission or present 0.0 ms, the card had run them 0.0, a wait for a memory value 0.0, title memory changed under shader writes 0.0, title memory read 0.0, a step of ours 0.0, lists in the air 0.0, bottom-of-pipe writes 0.0, a blocking fence wait 0.0` |
| 805 | 01:24:05-01:39:19 | `host: the relay per frame (VICTORY_RELAY=#): # flights landed in # landings ` | `2026-12-05T01:24:05.295396Z the relay per frame (VICTORY_RELAY=1): 7.0 flights landed in 7.0 landings by the thread that copies back, beside the submitting thread; that thread waited 3.1 ms for the card with nothing to land and 0.0 ms for fetches of card copies' pieces, and was 0.6 ms landing in all (the frame line's "copying back" is its time; "settles" above are waits of other threads for it)` |
| 805 | 01:24:05-01:39:19 | `host: bytes of submissions' own sent up per frame (VICTORY_SEND_OWN): # MB i` | `2026-12-05T01:24:05.295407Z bytes of submissions' own sent up per frame (VICTORY_SEND_OWN): 0.0 MB in 0 runs, 0 words in scatters; 0.00 ms taking them out of the CPU sides` |
| 805 | 01:24:05-01:39:19 | `land: landing per frame (VICTORY_LAND=# # threads): which pieces to fetch # ` | `2026-12-05T01:24:05.295420Z landing per frame (VICTORY_LAND=1, 3 threads): which pieces to fetch 0.01 ms, then the fetches (the relay's line); looking through copies in the PC's memory 0.00 ms beside them and 0.00 ms more; merging what was fetched 0.00 ms (0.00 ms on all threads, 0 jobs), merging the others 0.00 ms (0.00 on all threads); of the threads' time 0.00 ms waiting for the title's bytes g` |
| 805 | 01:24:05-01:39:19 | `land: landed per frame: # pieces, # with a new byte; of their # pages of # K` | `2026-12-05T01:24:05.295428Z landed per frame: 0 pieces, 0 with a new byte; of their 0 pages of 4 KiB 0 with a new byte (0.0 MB), 0.0 MB in blocks of 32 bytes with one, 0.00 MB put as dwords; 0 pieces through a view of ours (VICTORY_LAND_BESIDE=1), 0 through the title's; 0 pages not there; asked for twice in a landing 0.0 MB; held already by an earlier fetch 0 pieces 0.0 MB (VICTORY_LAND_SKIP=0)` |
| 805 | 01:24:05-01:39:19 | `host: title buffer copies at their place in the lists, per frame (VICTORY_CO` | `2026-12-05T01:24:05.295435Z title buffer copies at their place in the lists, per frame (VICTORY_COPIES_IN_PLACE): 0.0 of 0.0 KB, 0.0 of them out of what shaders wrote; 0.00 copies into textures out of what shaders wrote` |
| 805 | 01:24:05-01:39:19 | `host::card_steps: steps done on the card instead of waiting for flights, per frame (VICT` | `2026-12-05T01:24:05.295441Z steps done on the card instead of waiting for flights, per frame (VICTORY_CARD_STEPS=1): 0.00 fills, 0.00 buffer copies, 0.0 KB; 0.00 submissions refused and waited` |
| 805 | 01:24:05-01:39:19 | `port: renderer port # (VICTORY_PORT_CONSTANTS=#): # regions of the title's g` | `2026-12-05T01:24:05.295447Z renderer port 1 (VICTORY_PORT_CONSTANTS=1): 1 regions of the title's graphics memory in place (185 MB), 1 title buffers and windows placed in them (no host copy, nothing sent up or fetched back for them); per frame on the CPU: 0 fills read out of them (0.0 KB), 0.0 buffer copies touching them (0.0 KB); since the start refused: 0 not one stretch of a section, 0 not commi` |
| 805 | 01:24:05-01:39:19 | `port_cbv: renderer port # (VICTORY_PORT_CBV=#) per frame: # tables' constant buf` | `2026-12-05T01:24:05.295452Z renderer port 5 (VICTORY_PORT_CBV=1) per frame: 1 tables' constant buffers read by the card in place (0.1 KB not copied, no step at submission); copied as before: 0 not in place, 0 not on 16 bytes; 0 title slots' constant buffers with a raw twin` |
| 805 | 01:24:05-01:39:19 | `host: title bytes put in under flights' shader writes per frame (VICTORY_LAT` | `2026-12-05T01:24:05.295459Z title bytes put in under flights' shader writes per frame (VICTORY_LATE_WAIT=2): 0 pages looked at, 0 changed runs, 0.00 MB` |
| 805 | 01:24:05-01:39:19 | `host: the card's clock per frame: nothing of ours queued # ms (the card abou` | `2026-12-05T01:24:05.295467Z the card's clock per frame: nothing of ours queued 630.3 ms (the card about 0% busy by this count), 32.0 ms of that while the submitting thread was working (the card idle behind us), the rest while the title had not submitted; the submitting thread stood waiting for the card 0.0 ms` |
| 722 | 01:24:05-01:39:19 | `host: texture refreshes per frame, all threads: # ms, of them # ms waiting f` | `2026-12-05T01:24:05.295472Z texture refreshes per frame, all threads: 5.0 ms, of them 0.0 ms waiting for a texture another thread is refreshing, 0.0 ms asking the write watch and the guards, 0.0 ms waiting for title memory to hold still (the runtime remapping it); the rest is reading, hashing and detiling` |
| 165 | 01:24:09-01:39:18 | `host: host copies in the card's memory: # copies # MB, their bytes from befo` | `2026-12-05T01:24:09.236798Z host copies in the card's memory: 0 copies 0 MB, their bytes from before 0 MB; per frame: 0.0 MB sent up in 0 ranges, 0 pieces compared on the card, 0 of them fetched (0.0 MB) with 0.0 more waits for the card (0.0 ms)` |
| 165 | 01:24:09-01:39:18 | `host: # fps, # ms/frame (# preparing: copies # ms # MB, textures # ms # MB; ` | `2026-12-05T01:24:09.236803Z 30.0 fps, 33.3 ms/frame (0.2 preparing: copies 0.0 ms 0.0 MB, textures 0.0 ms 0.0 MB; 0.0 on the GPU; 0.0 copying back 0.0 MB), 1 draws/frame, dropped 0 without a host pipeline (768 being made) and 0 indirect; heap buffers 0.0 passes 0.0 ms; texture slots written so far: 120 placed, 70 of objects; textures picked by index: 62 uploaded so far (5 MB), 60 waiting, 0 passed` |
| 732 | 01:24:43-01:39:19 | `descriptor: raw twins of buffer views made per frame (VICTORY_RAW_VIEWS=#: none): ` | `2026-12-05T01:24:43.294897Z raw twins of buffer views made per frame (VICTORY_RAW_VIEWS=0: none): 2, of them 0.0 that do not begin on 16 bytes (0.0 null)` |
| 698 | 01:24:47-01:39:19 | `host: title buffer copies recorded per frame: # of them # continue the one b` | `2026-12-05T01:24:47.394957Z title buffer copies recorded per frame: 0, of them 0 continue the one before (VICTORY_JOIN_COPIES=1 makes those one copy with it: now off)` |
| 674 | 01:26:05-01:39:19 | `shadow: buffer views off their copy's elements (they were refused and read zer` | `2026-12-05T01:26:05.473834Z buffer views off their copy's elements (they were refused and read zeros; VICTORY_VIEW_BYTES=0 refuses them again): 0.1 asked for per frame, 0.1 copies of their own bytes made per frame, 1 kept` |
| 686 | 01:26:05-01:39:19 | `land: blocks landed in beside the guards per frame: # # of them held by the ` | `2026-12-05T01:26:05.473916Z blocks landed in beside the guards per frame: 6, 5 of them held by the copy they were landed through, which takes them no more (VICTORY_LAND_TAKEN=1)` |
| 692 | 01:26:05-01:39:19 | `shadow: shader writes looked for on the CPU per frame: # MB compared in # rang` | `2026-12-05T01:26:05.474019Z shader writes looked for on the CPU per frame: 0.0 MB compared in 0 ranges of windows outside buffers (0.0 MB snapshotted), 1.8 MB in 18 ranges of title buffers' copies (2.9 MB snapshotted), of them 0.0 MB in copies of 1 MiB or more (VICTORY_CARD_BUFFERS_MIN_MB=1 would have the card look there)` |
| 677 | 01:26:11-01:39:19 | `host: our passes over copies in the card's memory per frame: # hash passes o` | `2026-12-05T01:26:11.245673Z our passes over copies in the card's memory per frame: 0 hash passes over 12 pieces after ranges were sent up (VICTORY_CARD_REHASH_RUNS=1 joins them: now off), 0 compare passes` |
| 77 | 01:26:13-01:39:10 | `memory: title memory by address: # pages (# MB) in # arenas, # copies in all; ` | `2026-12-05T01:26:13.225604Z title memory by address: 7 pages (0 MB) in 1 arenas, 2 copies in all; per frame 17 dispatches that read, 0 that build, 0.0 pages that had no copy, 0.0 pages turned down, 0.0 results brought back; 7 pages looked at, 11.3 KB changed, 0.0 packed structures (0 there), 0.06 ms; 1 windows; since the last line 0 KB of packed structures came and 0 of them went, and pages for co` |

(families with count < 5 omitted from table: 1 families, 1 messages)

parse failures (trigger text present but regex missed): {"fps": 0, "clock": 0, "settle": 0, "settle_ms": 0, "texref": 0, "relay": 0, "heapsync": 0, "heapjobs": 0, "sendown": 0, "land": 0, "findcopies": 0, "cardcopies": 0}

## 2-6. Per-window medians [p10-p90], in ms per frame unless stated

Notes: fps lines come every ~5 s; all other per-frame blocks come every ~1 s (each is the mean per frame over its own 1 s window). "exact pairing" = block within 0.5 s of an fps line (same meter_lines call).

### (i) whole file, t >= first+60 s

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 4.80 [2.56-11.40] n=157 |
| fps.ms_per_frame | 210.10 [88.58-391.84] n=157 |
| fps.preparing_cpu_ms | 72.90 [34.98-194.60] n=157 |
| fps.copies_ms | 26.60 [10.16-72.12] n=157 |
| fps.copies_mb | 63.60 [40.48-84.82] n=157 |
| fps.textures_ms | 5.30 [2.30-85.10] n=157 |
| fps.textures_mb | 18.80 [5.60-49.34] n=157 |
| fps.on_GPU_submit_wait_ms | 46.60 [0.58-143.72] n=157 |
| fps.copying_back_ms | 12.70 [0.82-17.84] n=157 |
| fps.copying_back_mb | 21.60 [0.18-21.90] n=157 |
| fps.draws | 6821.00 [406.00-9545.40] n=157 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 33.70 [21.62-120.10] n=157 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 23.00 [0.59-59.45] n=157 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 40.58 [14.35-64.89] n=157 |
| clock.card_idle_ms (nothing of ours queued) | 35.80 [15.91-204.91] n=762 |
| clock.card_busy_pct | 73.00 [10.00-92.00] n=762 |
| clock.idle_while_submitting_thread_working_ms | 28.55 [2.12-120.13] n=762 |
| clock.submit_thread_stood_waiting_card_ms | 49.80 [0.43-149.43] n=762 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 88.19 [9.93-99.22] n=759 |
| settle.submissions_sent_ahead_per_frame | 31.50 [5.24-41.80] n=762 |
| settle.settles_per_frame | 4.80 [0.10-8.00] n=762 |
| settle.ms_waiting_for_card_in_settles | 49.80 [0.43-149.44] n=762 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=762 |
| settle.settled_for_lists_in_the_air (count/frame) | 4.80 [0.10-8.00] n=762 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-2.20] n=762 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=762 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=762 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=762 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=762 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=762 |
| settle_ms.settle_ms: lists in the air | 49.60 [0.43-146.19] n=762 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=762 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=762 |
| texref.texture_refreshes_all_threads_ms | 8.80 [5.00-141.76] n=713 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=713 |
| texref.of_them_asking_write_watch_ms | 2.20 [1.60-3.38] n=713 |
| texref.of_them_waiting_title_memory_hold_still_ms | 0.70 [0.00-125.82] n=713 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 4.70 [2.30-12.50] n=713 |
| relay.relay_flights_per_frame | 31.60 [5.18-41.79] n=762 |
| relay.relay_landings | 18.50 [4.72-23.20] n=762 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 105.85 [5.39-193.89] n=762 |
| relay.relay_thread_fetch_wait_ms | 0.00 [0.00-0.00] n=762 |
| relay.relay_thread_landing_ms | 29.20 [1.84-66.70] n=762 |
| heapsync.heap_sync_changed_pages | 473.20 [70.19-693.43] n=762 |
| heapsync.heap_sync_ms (all threads) | 23.17 [3.58-33.88] n=762 |
| heapsync.heap_sync_ms_waited_for | 5.25 [0.81-10.28] n=762 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=762 |
| heapjobs.heap_jobs_comparing_ms | 9.27 [1.23-14.36] n=762 |
| heapjobs.heap_jobs_sorting_ms | 1.44 [0.13-2.02] n=762 |
| sendown.send_own_MB | 6.90 [0.62-7.70] n=762 |
| sendown.send_own_runs | 33.00 [6.00-43.00] n=762 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 1.20 [0.05-5.63] n=762 |
| land.land_merge_fetched_ms | 0.00 [0.00-0.00] n=762 |
| land.land_merge_fetched_allthreads_ms | 0.00 [0.00-0.00] n=762 |
| land.land_jobs | 123.00 [2.10-129.00] n=762 |
| land.land_merge_others_ms | 7.42 [0.15-9.23] n=762 |
| land.land_merge_others_allthreads_ms | 19.28 [0.24-22.67] n=762 |
| land.land_threads_the_rest_ms | 5.86 [1.08-22.85] n=762 |
| findcopies.finding_copies_in_lists_refreshes_ms | 1.01 [0.03-1.21] n=762 |
| cardcopies.card_copies_extra_waits | 0.00 [0.00-0.00] n=157 |
| cardcopies.card_copies_extra_wait_ms | 0.00 [0.00-0.00] n=157 |
| (blocks of clock in this window) n_blocks | 762 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 713 |

### (ii) fps lines 5.0-5.6 and blocks paired exactly (<=0.5 s) to them

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 5.30 [5.00-5.52] n=9 |
| fps.ms_per_frame | 188.50 [180.80-200.32] n=9 |
| fps.preparing_cpu_ms | 98.50 [63.98-126.68] n=9 |
| fps.copies_ms | 27.00 [23.08-61.02] n=9 |
| fps.copies_mb | 68.30 [57.34-76.36] n=9 |
| fps.textures_ms | 6.80 [4.82-25.82] n=9 |
| fps.textures_mb | 20.90 [18.58-67.36] n=9 |
| fps.on_GPU_submit_wait_ms | 43.00 [18.64-82.28] n=9 |
| fps.copying_back_ms | 12.10 [10.72-17.94] n=9 |
| fps.copying_back_mb | 21.40 [20.46-22.28] n=9 |
| fps.draws | 5195.00 [3485.40-9680.80] n=9 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 36.10 [27.58-109.04] n=9 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 23.29 [9.79-44.09] n=9 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 53.36 [34.48-68.30] n=9 |
| clock.card_idle_ms (nothing of ours queued) | 62.60 [34.50-106.78] n=9 |
| clock.card_busy_pct | 69.00 [44.40-81.80] n=9 |
| clock.idle_while_submitting_thread_working_ms | 45.30 [25.48-70.86] n=9 |
| clock.submit_thread_stood_waiting_card_ms | 43.00 [18.62-82.28] n=9 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 86.85 [33.77-98.70] n=9 |
| settle.submissions_sent_ahead_per_frame | 30.80 [28.16-39.70] n=9 |
| settle.settles_per_frame | 4.00 [3.02-7.38] n=9 |
| settle.ms_waiting_for_card_in_settles | 43.00 [18.64-82.28] n=9 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=9 |
| settle.settled_for_lists_in_the_air (count/frame) | 4.00 [3.02-7.38] n=9 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-0.00] n=9 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=9 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=9 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=9 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=9 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=9 |
| settle_ms.settle_ms: lists in the air | 43.00 [18.64-82.28] n=9 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=9 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=9 |
| texref.texture_refreshes_all_threads_ms | 11.60 [7.48-57.24] n=9 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=9 |
| texref.of_them_asking_write_watch_ms | 2.10 [1.58-4.10] n=9 |
| texref.of_them_waiting_title_memory_hold_still_ms | 2.90 [0.10-21.56] n=9 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 4.80 [4.02-14.98] n=9 |
| relay.relay_flights_per_frame | 31.20 [28.18-39.44] n=9 |
| relay.relay_landings | 18.20 [16.72-21.56] n=9 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 104.60 [64.16-123.54] n=9 |
| relay.relay_thread_fetch_wait_ms | 0.00 [0.00-0.00] n=9 |
| relay.relay_thread_landing_ms | 27.20 [22.84-30.14] n=9 |
| heapsync.heap_sync_changed_pages | 515.20 [389.84-594.64] n=9 |
| heapsync.heap_sync_ms (all threads) | 25.37 [21.73-32.39] n=9 |
| heapsync.heap_sync_ms_waited_for | 6.98 [5.69-13.67] n=9 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=9 |
| heapjobs.heap_jobs_comparing_ms | 10.34 [7.16-12.16] n=9 |
| heapjobs.heap_jobs_sorting_ms | 1.47 [1.08-2.03] n=9 |
| sendown.send_own_MB | 6.60 [5.90-7.50] n=9 |
| sendown.send_own_runs | 35.00 [31.00-40.60] n=9 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 0.99 [0.80-3.47] n=9 |
| land.land_merge_fetched_ms | 0.00 [0.00-0.00] n=9 |
| land.land_merge_fetched_allthreads_ms | 0.00 [0.00-0.00] n=9 |
| land.land_jobs | 121.00 [109.80-128.00] n=9 |
| land.land_merge_others_ms | 7.40 [6.76-8.82] n=9 |
| land.land_merge_others_allthreads_ms | 19.18 [17.92-22.71] n=9 |
| land.land_threads_the_rest_ms | 5.65 [2.44-7.34] n=9 |
| findcopies.finding_copies_in_lists_refreshes_ms | 0.95 [0.83-1.17] n=9 |
| cardcopies.card_copies_extra_waits | 0.00 [0.00-0.00] n=9 |
| cardcopies.card_copies_extra_wait_ms | 0.00 [0.00-0.00] n=9 |
| (blocks of clock in this window) n_blocks | 9 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 9 |

### (ii-b) blocks whose nearest fps line (<=2.6 s) is 5.0-5.6 (approximate)

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 5.30 [5.00-5.52] n=9 |
| fps.ms_per_frame | 188.50 [180.80-200.32] n=9 |
| fps.preparing_cpu_ms | 98.50 [63.98-126.68] n=9 |
| fps.copies_ms | 27.00 [23.08-61.02] n=9 |
| fps.copies_mb | 68.30 [57.34-76.36] n=9 |
| fps.textures_ms | 6.80 [4.82-25.82] n=9 |
| fps.textures_mb | 20.90 [18.58-67.36] n=9 |
| fps.on_GPU_submit_wait_ms | 43.00 [18.64-82.28] n=9 |
| fps.copying_back_ms | 12.10 [10.72-17.94] n=9 |
| fps.copying_back_mb | 21.40 [20.46-22.28] n=9 |
| fps.draws | 5195.00 [3485.40-9680.80] n=9 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 36.10 [27.58-109.04] n=9 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 23.29 [9.79-44.09] n=9 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 53.36 [34.48-68.30] n=9 |
| clock.card_idle_ms (nothing of ours queued) | 42.40 [18.30-115.12] n=44 |
| clock.card_busy_pct | 74.00 [42.00-85.00] n=44 |
| clock.idle_while_submitting_thread_working_ms | 32.65 [17.46-77.36] n=44 |
| clock.submit_thread_stood_waiting_card_ms | 49.40 [20.96-83.93] n=44 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 90.66 [57.43-99.28] n=44 |
| settle.submissions_sent_ahead_per_frame | 31.95 [28.00-39.58] n=44 |
| settle.settles_per_frame | 4.75 [3.13-7.51] n=44 |
| settle.ms_waiting_for_card_in_settles | 49.40 [20.96-83.93] n=44 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=44 |
| settle.settled_for_lists_in_the_air (count/frame) | 4.75 [3.13-7.51] n=44 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-0.00] n=44 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=44 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=44 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=44 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=44 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=44 |
| settle_ms.settle_ms: lists in the air | 49.40 [20.96-83.93] n=44 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=44 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=44 |
| texref.texture_refreshes_all_threads_ms | 9.95 [6.13-80.80] n=44 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=44 |
| texref.of_them_asking_write_watch_ms | 2.30 [1.70-3.47] n=44 |
| texref.of_them_waiting_title_memory_hold_still_ms | 0.75 [0.10-75.88] n=44 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 4.70 [2.83-34.24] n=44 |
| relay.relay_flights_per_frame | 32.15 [28.00-39.49] n=44 |
| relay.relay_landings | 17.90 [16.30-22.21] n=44 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 103.35 [59.79-124.12] n=44 |
| relay.relay_thread_fetch_wait_ms | 0.00 [0.00-0.00] n=44 |
| relay.relay_thread_landing_ms | 28.35 [23.42-42.10] n=44 |
| heapsync.heap_sync_changed_pages | 526.85 [370.58-603.46] n=44 |
| heapsync.heap_sync_ms (all threads) | 25.27 [19.53-29.39] n=44 |
| heapsync.heap_sync_ms_waited_for | 5.93 [4.21-9.04] n=44 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=44 |
| heapjobs.heap_jobs_comparing_ms | 10.25 [7.16-12.80] n=44 |
| heapjobs.heap_jobs_sorting_ms | 1.46 [0.98-2.21] n=44 |
| sendown.send_own_MB | 6.60 [5.80-7.50] n=44 |
| sendown.send_own_runs | 33.00 [30.00-42.50] n=44 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 1.29 [0.82-3.14] n=44 |
| land.land_merge_fetched_ms | 0.00 [0.00-0.00] n=44 |
| land.land_merge_fetched_allthreads_ms | 0.00 [0.00-0.00] n=44 |
| land.land_jobs | 122.00 [110.00-128.00] n=44 |
| land.land_merge_others_ms | 7.41 [6.91-8.63] n=44 |
| land.land_merge_others_allthreads_ms | 19.39 [18.18-21.99] n=44 |
| land.land_threads_the_rest_ms | 5.69 [2.76-16.46] n=44 |
| findcopies.finding_copies_in_lists_refreshes_ms | 1.00 [0.78-1.16] n=44 |
| cardcopies.card_copies_extra_waits | 0.00 [0.00-0.00] n=9 |
| cardcopies.card_copies_extra_wait_ms | 0.00 [0.00-0.00] n=9 |
| (blocks of clock in this window) n_blocks | 44 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 44 |

### (iv) slow part only: nearest fps line (<=2.6 s) < 15 fps, t >= first+60 s (drops the 30 fps city/loading)

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 4.50 [2.23-9.27] n=142 |
| fps.ms_per_frame | 220.75 [108.42-450.34] n=142 |
| fps.preparing_cpu_ms | 76.35 [53.50-220.07] n=142 |
| fps.copies_ms | 28.85 [17.61-73.86] n=142 |
| fps.copies_mb | 64.50 [54.11-85.66] n=142 |
| fps.textures_ms | 5.85 [3.31-98.06] n=142 |
| fps.textures_mb | 20.30 [8.11-50.06] n=142 |
| fps.on_GPU_submit_wait_ms | 54.25 [17.22-146.96] n=142 |
| fps.copying_back_ms | 13.20 [10.50-18.08] n=142 |
| fps.copying_back_mb | 21.70 [21.11-21.90] n=142 |
| fps.draws | 6955.50 [3194.80-9555.00] n=142 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 36.00 [20.06-135.04] n=142 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 26.48 [6.42-59.86] n=142 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 45.84 [21.60-65.51] n=142 |
| clock.card_idle_ms (nothing of ours queued) | 39.90 [15.32-210.94] n=673 |
| clock.card_busy_pct | 76.00 [37.20-92.00] n=673 |
| clock.idle_while_submitting_thread_working_ms | 31.60 [13.80-126.12] n=673 |
| clock.submit_thread_stood_waiting_card_ms | 57.70 [17.12-151.96] n=673 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 90.63 [46.81-99.33] n=670 |
| settle.submissions_sent_ahead_per_frame | 31.80 [28.10-42.20] n=673 |
| settle.settles_per_frame | 5.20 [3.10-8.20] n=673 |
| settle.ms_waiting_for_card_in_settles | 57.70 [17.12-151.96] n=673 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=673 |
| settle.settled_for_lists_in_the_air (count/frame) | 5.20 [3.10-8.16] n=673 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-2.90] n=673 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=673 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=673 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=673 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=673 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=673 |
| settle_ms.settle_ms: lists in the air | 57.40 [17.10-148.60] n=673 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=673 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=673 |
| texref.texture_refreshes_all_threads_ms | 9.10 [5.10-126.12] n=673 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=673 |
| texref.of_them_asking_write_watch_ms | 2.20 [1.70-3.40] n=673 |
| texref.of_them_waiting_title_memory_hold_still_ms | 0.80 [0.00-115.54] n=673 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 4.80 [2.50-12.50] n=673 |
| relay.relay_flights_per_frame | 31.80 [28.10-42.00] n=673 |
| relay.relay_landings | 19.00 [16.20-23.58] n=673 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 112.80 [60.00-195.88] n=673 |
| relay.relay_thread_fetch_wait_ms | 0.00 [0.00-0.00] n=673 |
| relay.relay_thread_landing_ms | 30.70 [22.10-67.58] n=673 |
| heapsync.heap_sync_changed_pages | 487.50 [379.50-703.06] n=673 |
| heapsync.heap_sync_ms (all threads) | 24.05 [17.60-34.83] n=673 |
| heapsync.heap_sync_ms_waited_for | 5.74 [1.88-10.68] n=673 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=673 |
| heapjobs.heap_jobs_comparing_ms | 9.64 [7.04-14.53] n=673 |
| heapjobs.heap_jobs_sorting_ms | 1.48 [0.99-2.05] n=673 |
| sendown.send_own_MB | 7.00 [5.80-7.80] n=673 |
| sendown.send_own_runs | 33.00 [30.00-44.00] n=673 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 1.38 [0.80-6.54] n=673 |
| land.land_merge_fetched_ms | 0.00 [0.00-0.00] n=673 |
| land.land_merge_fetched_allthreads_ms | 0.00 [0.00-0.00] n=673 |
| land.land_jobs | 124.00 [110.00-129.00] n=673 |
| land.land_merge_others_ms | 7.51 [6.72-9.31] n=673 |
| land.land_merge_others_allthreads_ms | 19.51 [17.86-22.87] n=673 |
| land.land_threads_the_rest_ms | 6.94 [2.74-23.39] n=673 |
| findcopies.finding_copies_in_lists_refreshes_ms | 1.03 [0.80-1.24] n=673 |
| cardcopies.card_copies_extra_waits | 0.00 [0.00-0.00] n=142 |
| cardcopies.card_copies_extra_wait_ms | 0.00 [0.00-0.00] n=142 |
| (blocks of clock in this window) n_blocks | 673 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 673 |

### (iii) phase1 (0MB), ready+20 s .. end

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 4.40 [1.18-6.82] n=29 |
| fps.ms_per_frame | 227.80 [147.10-867.56] n=29 |
| fps.preparing_cpu_ms | 98.50 [70.12-517.96] n=29 |
| fps.copies_ms | 37.20 [25.76-75.92] n=29 |
| fps.copies_mb | 77.40 [58.16-95.68] n=29 |
| fps.textures_ms | 10.40 [4.82-223.52] n=29 |
| fps.textures_mb | 41.20 [11.74-62.42] n=29 |
| fps.on_GPU_submit_wait_ms | 47.00 [25.68-116.46] n=29 |
| fps.copying_back_ms | 13.00 [10.90-16.36] n=29 |
| fps.copying_back_mb | 21.80 [17.88-23.30] n=29 |
| fps.draws | 7111.00 [5628.80-8779.40] n=29 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 43.30 [19.34-154.84] n=29 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 23.29 [3.66-50.11] n=29 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 50.65 [31.43-70.17] n=29 |
| clock.card_idle_ms (nothing of ours queued) | 53.90 [24.36-410.84] n=137 |
| clock.card_busy_pct | 72.00 [26.60-86.40] n=137 |
| clock.idle_while_submitting_thread_working_ms | 42.40 [18.04-319.10] n=137 |
| clock.submit_thread_stood_waiting_card_ms | 56.80 [28.42-113.22] n=137 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 84.87 [55.25-98.45] n=137 |
| settle.submissions_sent_ahead_per_frame | 40.00 [30.96-45.08] n=137 |
| settle.settles_per_frame | 5.00 [3.00-7.00] n=137 |
| settle.ms_waiting_for_card_in_settles | 56.80 [28.42-113.22] n=137 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=137 |
| settle.settled_for_lists_in_the_air (count/frame) | 5.00 [3.00-6.94] n=137 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-1.70] n=137 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=137 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=137 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=137 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=137 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=137 |
| settle_ms.settle_ms: lists in the air | 56.80 [28.42-112.74] n=137 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=137 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=137 |
| texref.texture_refreshes_all_threads_ms | 16.90 [6.80-620.02] n=137 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=137 |
| texref.of_them_asking_write_watch_ms | 3.00 [2.00-3.90] n=137 |
| texref.of_them_waiting_title_memory_hold_still_ms | 3.20 [0.20-615.72] n=137 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 8.20 [2.82-15.04] n=137 |
| relay.relay_flights_per_frame | 40.10 [31.12-45.08] n=137 |
| relay.relay_landings | 21.50 [17.60-25.88] n=137 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 114.80 [95.68-168.42] n=137 |
| relay.relay_thread_fetch_wait_ms | 0.00 [0.00-0.00] n=137 |
| relay.relay_thread_landing_ms | 40.90 [24.98-106.30] n=137 |
| heapsync.heap_sync_changed_pages | 629.00 [453.60-769.32] n=137 |
| heapsync.heap_sync_ms (all threads) | 28.65 [22.65-37.00] n=137 |
| heapsync.heap_sync_ms_waited_for | 6.20 [3.05-11.22] n=137 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=137 |
| heapjobs.heap_jobs_comparing_ms | 12.44 [8.06-15.75] n=137 |
| heapjobs.heap_jobs_sorting_ms | 1.70 [1.19-2.19] n=137 |
| sendown.send_own_MB | 7.50 [6.66-8.10] n=137 |
| sendown.send_own_runs | 40.00 [32.60-46.00] n=137 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 0.91 [0.77-1.81] n=137 |
| land.land_merge_fetched_ms | 0.00 [0.00-0.00] n=137 |
| land.land_merge_fetched_allthreads_ms | 0.00 [0.00-0.00] n=137 |
| land.land_jobs | 127.00 [121.00-132.00] n=137 |
| land.land_merge_others_ms | 8.06 [7.04-9.79] n=137 |
| land.land_merge_others_allthreads_ms | 20.89 [18.48-23.66] n=137 |
| land.land_threads_the_rest_ms | 10.33 [2.96-30.55] n=137 |
| findcopies.finding_copies_in_lists_refreshes_ms | 1.02 [0.82-1.18] n=137 |
| cardcopies.card_copies_extra_waits | 0.00 [0.00-0.00] n=29 |
| cardcopies.card_copies_extra_wait_ms | 0.00 [0.00-0.00] n=29 |
| (blocks of clock in this window) n_blocks | 137 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 137 |

### (iii) phase2 (1024MB), ready+20 s .. end

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 5.00 [1.36-7.46] n=29 |
| fps.ms_per_frame | 200.30 [133.32-745.24] n=29 |
| fps.preparing_cpu_ms | 84.90 [65.28-222.50] n=29 |
| fps.copies_ms | 33.80 [19.54-79.40] n=29 |
| fps.copies_mb | 68.30 [57.44-86.28] n=29 |
| fps.textures_ms | 6.80 [3.82-108.86] n=29 |
| fps.textures_mb | 18.00 [8.04-38.14] n=29 |
| fps.on_GPU_submit_wait_ms | 55.10 [24.14-158.50] n=29 |
| fps.copying_back_ms | 13.40 [10.36-17.00] n=29 |
| fps.copying_back_mb | 21.40 [20.68-21.82] n=29 |
| fps.draws | 7564.00 [3841.20-10410.20] n=29 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 33.70 [19.82-332.46] n=29 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 31.90 [4.99-52.88] n=29 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 45.93 [26.48-59.30] n=29 |
| clock.card_idle_ms (nothing of ours queued) | 44.85 [19.01-213.70] n=142 |
| clock.card_busy_pct | 76.00 [39.10-87.00] n=142 |
| clock.idle_while_submitting_thread_working_ms | 33.95 [16.63-163.05] n=142 |
| clock.submit_thread_stood_waiting_card_ms | 62.80 [25.33-157.56] n=142 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 90.81 [41.29-99.03] n=142 |
| settle.submissions_sent_ahead_per_frame | 33.05 [29.63-42.30] n=142 |
| settle.settles_per_frame | 6.20 [4.00-7.48] n=142 |
| settle.ms_waiting_for_card_in_settles | 62.80 [25.33-157.57] n=142 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=142 |
| settle.settled_for_lists_in_the_air (count/frame) | 6.20 [4.00-7.48] n=142 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-0.00] n=142 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=142 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=142 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=142 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=142 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=142 |
| settle_ms.settle_ms: lists in the air | 62.55 [25.33-153.41] n=142 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=142 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=142 |
| texref.texture_refreshes_all_threads_ms | 10.75 [6.21-180.30] n=142 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=142 |
| texref.of_them_asking_write_watch_ms | 2.50 [1.70-3.49] n=142 |
| texref.of_them_waiting_title_memory_hold_still_ms | 0.80 [0.01-176.45] n=142 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 5.00 [2.81-10.50] n=142 |
| relay.relay_flights_per_frame | 32.95 [29.71-42.49] n=142 |
| relay.relay_landings | 18.65 [16.42-23.27] n=142 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 114.30 [77.78-180.19] n=142 |
| relay.relay_thread_fetch_wait_ms | 0.00 [0.00-0.00] n=142 |
| relay.relay_thread_landing_ms | 32.80 [24.21-76.70] n=142 |
| heapsync.heap_sync_changed_pages | 571.20 [467.52-729.70] n=142 |
| heapsync.heap_sync_ms (all threads) | 27.16 [22.96-35.54] n=142 |
| heapsync.heap_sync_ms_waited_for | 6.76 [3.37-10.85] n=142 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=142 |
| heapjobs.heap_jobs_comparing_ms | 11.98 [9.39-15.18] n=142 |
| heapjobs.heap_jobs_sorting_ms | 1.71 [1.12-2.33] n=142 |
| sendown.send_own_MB | 7.00 [6.11-7.70] n=142 |
| sendown.send_own_runs | 35.00 [31.00-40.00] n=142 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 1.56 [0.95-3.38] n=142 |
| land.land_merge_fetched_ms | 0.00 [0.00-0.00] n=142 |
| land.land_merge_fetched_allthreads_ms | 0.00 [0.00-0.00] n=142 |
| land.land_jobs | 122.00 [114.10-129.00] n=142 |
| land.land_merge_others_ms | 7.63 [6.88-9.01] n=142 |
| land.land_merge_others_allthreads_ms | 19.88 [18.28-22.96] n=142 |
| land.land_threads_the_rest_ms | 7.69 [3.26-26.22] n=142 |
| findcopies.finding_copies_in_lists_refreshes_ms | 1.10 [0.91-1.31] n=142 |
| cardcopies.card_copies_extra_waits | 0.00 [0.00-0.00] n=29 |
| cardcopies.card_copies_extra_wait_ms | 0.00 [0.00-0.00] n=29 |
| (blocks of clock in this window) n_blocks | 142 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 142 |

### (iii) phase3 (2048MB), ready+20 s .. end

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 8.40 [2.84-9.92] n=29 |
| fps.ms_per_frame | 119.60 [100.44-354.28] n=29 |
| fps.preparing_cpu_ms | 69.70 [54.76-118.82] n=29 |
| fps.copies_ms | 27.10 [18.82-54.18] n=29 |
| fps.copies_mb | 59.40 [52.80-80.56] n=29 |
| fps.textures_ms | 4.10 [3.28-6.52] n=29 |
| fps.textures_mb | 15.30 [12.26-22.46] n=29 |
| fps.on_GPU_submit_wait_ms | 22.10 [10.62-67.96] n=29 |
| fps.copying_back_ms | 14.70 [11.68-18.62] n=29 |
| fps.copying_back_mb | 21.20 [19.26-21.52] n=29 |
| fps.draws | 3562.00 [2790.60-6782.80] n=29 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 35.40 [22.04-150.70] n=29 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 17.08 [9.34-25.59] n=29 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 54.45 [33.29-65.10] n=29 |
| clock.card_idle_ms (nothing of ours queued) | 43.10 [21.70-198.84] n=143 |
| clock.card_busy_pct | 68.00 [32.60-79.00] n=143 |
| clock.idle_while_submitting_thread_working_ms | 30.10 [18.62-83.18] n=143 |
| clock.submit_thread_stood_waiting_card_ms | 20.30 [10.98-55.56] n=143 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 85.04 [37.07-97.54] n=143 |
| settle.submissions_sent_ahead_per_frame | 28.20 [27.20-31.16] n=143 |
| settle.settles_per_frame | 4.00 [2.50-5.08] n=143 |
| settle.ms_waiting_for_card_in_settles | 20.30 [10.98-55.56] n=143 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=143 |
| settle.settled_for_lists_in_the_air (count/frame) | 4.00 [2.50-5.08] n=143 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-0.00] n=143 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=143 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=143 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=143 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=143 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=143 |
| settle_ms.settle_ms: lists in the air | 20.30 [10.98-55.56] n=143 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=143 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=143 |
| texref.texture_refreshes_all_threads_ms | 6.50 [4.80-12.54] n=143 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=143 |
| texref.of_them_asking_write_watch_ms | 1.80 [1.50-2.40] n=143 |
| texref.of_them_waiting_title_memory_hold_still_ms | 0.30 [0.00-3.10] n=143 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 3.90 [2.90-6.46] n=143 |
| relay.relay_flights_per_frame | 28.20 [27.20-31.16] n=143 |
| relay.relay_landings | 16.80 [15.80-19.00] n=143 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 61.10 [54.22-116.68] n=143 |
| relay.relay_thread_fetch_wait_ms | 0.00 [0.00-0.00] n=143 |
| relay.relay_thread_landing_ms | 26.20 [21.12-46.76] n=143 |
| heapsync.heap_sync_changed_pages | 411.20 [361.32-605.36] n=143 |
| heapsync.heap_sync_ms (all threads) | 24.17 [18.53-35.66] n=143 |
| heapsync.heap_sync_ms_waited_for | 7.52 [4.99-12.56] n=143 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=143 |
| heapjobs.heap_jobs_comparing_ms | 9.48 [7.70-13.70] n=143 |
| heapjobs.heap_jobs_sorting_ms | 1.07 [0.89-1.73] n=143 |
| sendown.send_own_MB | 5.90 [5.42-6.98] n=143 |
| sendown.send_own_runs | 31.00 [29.20-37.00] n=143 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 1.67 [0.93-3.38] n=143 |
| land.land_merge_fetched_ms | 0.00 [0.00-0.00] n=143 |
| land.land_merge_fetched_allthreads_ms | 0.00 [0.00-0.00] n=143 |
| land.land_jobs | 111.00 [106.20-122.00] n=143 |
| land.land_merge_others_ms | 7.69 [7.01-9.39] n=143 |
| land.land_merge_others_allthreads_ms | 19.57 [17.81-22.95] n=143 |
| land.land_threads_the_rest_ms | 4.91 [2.57-21.75] n=143 |
| findcopies.finding_copies_in_lists_refreshes_ms | 0.92 [0.72-1.10] n=143 |
| cardcopies.card_copies_extra_waits | 0.00 [0.00-0.00] n=29 |
| cardcopies.card_copies_extra_wait_ms | 0.00 [0.00-0.00] n=29 |
| (blocks of clock in this window) n_blocks | 143 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 143 |

### (iii) phase4 (0MB), ready+20 s .. end

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 4.10 [3.60-4.50] n=28 |
| fps.ms_per_frame | 244.05 [220.71-274.97] n=28 |
| fps.preparing_cpu_ms | 56.60 [49.00-91.03] n=28 |
| fps.copies_ms | 18.50 [16.95-34.66] n=28 |
| fps.copies_mb | 62.40 [60.41-65.54] n=28 |
| fps.textures_ms | 5.25 [2.30-8.03] n=28 |
| fps.textures_mb | 24.80 [6.72-41.77] n=28 |
| fps.on_GPU_submit_wait_ms | 141.95 [130.12-164.99] n=28 |
| fps.copying_back_ms | 11.70 [10.27-17.19] n=28 |
| fps.copying_back_mb | 21.80 [21.70-21.80] n=28 |
| fps.draws | 9483.50 [9349.20-9569.70] n=28 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 40.65 [24.04-50.99] n=28 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 59.80 [50.67-65.15] n=28 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 23.39 [19.55-36.32] n=28 |
| clock.card_idle_ms (nothing of ours queued) | 21.70 [1.96-103.98] n=139 |
| clock.card_busy_pct | 91.00 [68.00-99.00] n=139 |
| clock.idle_while_submitting_thread_working_ms | 20.10 [1.68-61.54] n=139 |
| clock.submit_thread_stood_waiting_card_ms | 144.80 [127.84-165.78] n=139 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 96.78 [48.75-100.00] n=136 |
| settle.submissions_sent_ahead_per_frame | 31.80 [31.00-33.04] n=139 |
| settle.settles_per_frame | 8.00 [6.78-9.04] n=139 |
| settle.ms_waiting_for_card_in_settles | 144.80 [127.84-165.78] n=139 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=139 |
| settle.settled_for_lists_in_the_air (count/frame) | 7.80 [6.70-9.00] n=139 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-8.48] n=139 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=139 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=139 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=139 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=139 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=139 |
| settle_ms.settle_ms: lists in the air | 143.50 [125.20-162.70] n=139 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=139 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=139 |
| texref.texture_refreshes_all_threads_ms | 7.40 [4.18-15.50] n=139 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=139 |
| texref.of_them_asking_write_watch_ms | 2.10 [1.80-2.40] n=139 |
| texref.of_them_waiting_title_memory_hold_still_ms | 0.20 [0.00-5.50] n=139 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 4.90 [2.18-10.20] n=139 |
| relay.relay_flights_per_frame | 32.00 [31.00-33.00] n=139 |
| relay.relay_landings | 19.60 [18.16-21.00] n=139 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 190.90 [172.28-212.38] n=139 |
| relay.relay_thread_fetch_wait_ms | 0.00 [0.00-0.00] n=139 |
| relay.relay_thread_landing_ms | 30.90 [23.18-52.72] n=139 |
| heapsync.heap_sync_changed_pages | 458.00 [423.76-522.28] n=139 |
| heapsync.heap_sync_ms (all threads) | 18.51 [16.73-22.65] n=139 |
| heapsync.heap_sync_ms_waited_for | 2.12 [1.36-4.00] n=139 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=139 |
| heapjobs.heap_jobs_comparing_ms | 7.51 [6.78-9.50] n=139 |
| heapjobs.heap_jobs_sorting_ms | 1.49 [1.40-1.64] n=139 |
| sendown.send_own_MB | 7.00 [6.80-7.20] n=139 |
| sendown.send_own_runs | 32.00 [31.00-34.00] n=139 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 4.32 [0.84-16.70] n=139 |
| land.land_merge_fetched_ms | 0.00 [0.00-0.00] n=139 |
| land.land_merge_fetched_allthreads_ms | 0.00 [0.00-0.00] n=139 |
| land.land_jobs | 127.00 [125.00-128.00] n=139 |
| land.land_merge_others_ms | 6.91 [6.61-7.32] n=139 |
| land.land_merge_others_allthreads_ms | 18.61 [17.78-19.75] n=139 |
| land.land_threads_the_rest_ms | 8.77 [3.43-21.93] n=139 |
| findcopies.finding_copies_in_lists_refreshes_ms | 1.09 [0.98-1.25] n=139 |
| cardcopies.card_copies_extra_waits | 0.00 [0.00-0.00] n=28 |
| cardcopies.card_copies_extra_wait_ms | 0.00 [0.00-0.00] n=28 |
| (blocks of clock in this window) n_blocks | 139 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 139 |

## 5-7. Presence checks (count of tracing messages matching; example)

| pattern | count | example |
|---|---|---|
| GPU_TIMING / gpu timing | 0 | absent (count 0) |
| per-shader GPU ms | 0 | absent (count 0) |
| list calls | 0 | absent (count 0) |
| outside our spans | 0 | absent (count 0) |
| bind: tables | 0 | absent (count 0) |
| user + kernel (thread CPU) | 0 | absent (count 0) |
| recording per frame | 0 | absent (count 0) |
| by thread | 0 | absent (count 0) |
| detile / detiling | 722 | `2026-12-05T01:24:05.295472Z texture refreshes per frame, all threads: 5.0 ms, of them 0.0 ms waiting for a texture another thread is refreshing, 0.0 ms asking the write watch and the guards, 0.0 ms waiting for title memory to hold still (the runtime remapping it); the rest is reading, hashing and detiling` |
| texture refreshes per frame, all threads | 722 | `2026-12-05T01:24:05.295472Z texture refreshes per frame, all threads: 5.0 ms, of them 0.0 ms waiting for a texture another thread is refreshing, 0.0 ms asking the write watch and the guards, 0.0 ms waiting for title memory to hold still (the runtime remapping it); the rest is reading, hashing and detiling` |
| texture refreshes that did not wait | 0 | absent (count 0) |
| preparing (fps line) | 165 | `2026-12-05T01:24:09.236803Z 30.0 fps, 33.3 ms/frame (0.2 preparing: copies 0.0 ms 0.0 MB, textures 0.0 ms 0.0 MB; 0.0 on the GPU; 0.0 copying back 0.0 MB), 1 draws/frame, dropped 0 without a host pipeline (768 being made) and 0 indirect; heap buffers 0.0 passes 0.0 ms; texture slots written so far: 120 placed, 70 of objects; textures picked by index: 62 uploaded so far (5 MB), 60 waiting, 0 passed` |
| prepare (other) | 0 | absent (count 0) |

fps lines total n=165; fps overall 5.00 [2.60-30.00] n=165; lines with 5.0<=fps<=5.6: 9
clock blocks total 805, exact-paired to an fps line: 165
consistency: (100*(1-idle/ms_per_frame_from_fps_line)) - reported busy% over exact pairs: -0.01 [-0.39-0.38] n=165


# FILE B (run-belobug-f2-p21.log)

entries (tracing messages, continuation lines joined): 24808; span 00:35:53 UTC -> 00:43:14 UTC (441 s)

## 1. Catalogue of periodic families (keywords: per frame / fps / stood waiting / lists in the air / card+busy / process memory)

| count | first-last UTC | family (target: first 70 chars, numbers masked) | example (<=400 chars) |
|---|---|---|---|
| 41 | 00:36:08-00:43:08 | `vram: process memory (private commit, resident, page faults since the last l` | `2026-12-05T00:36:08.566938Z process memory (private commit, resident, page faults since the last line) process_private_mb=4463 working_set_mb=2000 cpu_side_reserved_mb=0 cpu_side_committed_mb=0 cpu_side_blocks_touched=0 cpu_side_ranges_made=0 page_faults_total=648048 page_faults_interval=648048 page_faults_per_s="539590" non_local_used_mb=587 uptime_s=1` |
| 377 | 00:36:09-00:43:13 | `host: indirect mesh dispatches: the largest group count asked for # (run: at` | `2026-12-05T00:36:09.978197Z indirect mesh dispatches: the largest group count asked for 0 (run: at most 65535), 0 groups asked per frame; at most 0 groups in one dispatch, 0 groups per frame past the output buffer and not drawn (16 MiB, VICTORY_MESH_INDIRECT_MB); 0.00 indirect records a frame ran empty for want of their list's budget (2^27), the largest cost of one 0 (0: under 2^22); 0.0 passes a ` |
| 377 | 00:36:09-00:43:13 | `descriptor: the heaps' records' jobs per frame (VICTORY_SYNC_FINE=# VICTORY_SYNC_I` | `2026-12-05T00:36:09.978225Z the heaps' records' jobs per frame (VICTORY_SYNC_FINE=0, VICTORY_SYNC_IN_PLACE=1): on all threads 0.00 ms reading pages, 18.25 comparing (in place: reading too), 0.59 sorting out; writes of slots 42 leaving the spans alone (VICTORY_SPANS_QUICK), 20 under their lock; 0 pages read in place not all there` |
| 377 | 00:36:09-00:43:13 | `descriptor: descriptor records the title copied into its heap as bytes (VICTORY_HE` | `2026-12-05T00:36:09.978235Z descriptor records the title copied into its heap as bytes (VICTORY_HEAP_SYNC=0: not looked for): per frame 203.7 changed heap pages, 417109 slots looked at, 21.3 whose record was new and was mirrored, 0.3 new ones of draws' tables left to the draws, 26.0 that waited for a draw first, 6.86 ms (0.05 ms waited for); of the mirrored 109185 no views (with those of slots tha` |
| 377 | 00:36:09-00:43:13 | `host: submissions sent ahead per frame: # in # settles (# flights each time)` | `2026-12-05T00:36:09.978258Z submissions sent ahead per frame: 4.0 in 0.0 settles (0.0 flights each time), 0.0 ms waiting for the card in them; settled for: a synchronous submission or present 0.0, the card had run them 0.0, a wait for a memory value 0.0, title memory changed under shader writes 0.0, title memory read 0.0 (by a buffer copy 0.0, a fill of upload memory 0.0, a texture 0.0), a step of` |
| 377 | 00:36:09-00:43:13 | `host: of the waiting for the card in settles, per frame, by what settled: a ` | `2026-12-05T00:36:09.978272Z of the waiting for the card in settles, per frame, by what settled: a synchronous submission or present 0.0 ms, the card had run them 0.0, a wait for a memory value 0.0, title memory changed under shader writes 0.0, title memory read 0.0, a step of ours 0.0, lists in the air 0.0, bottom-of-pipe writes 0.0, a blocking fence wait 0.0` |
| 377 | 00:36:09-00:43:13 | `host: the relay per frame (VICTORY_RELAY=#): # flights landed in # landings ` | `2026-12-05T00:36:09.978280Z the relay per frame (VICTORY_RELAY=1): 3.3 flights landed in 3.3 landings by the thread that copies back, beside the submitting thread; that thread waited 2.9 ms for the card with nothing to land and 0.0 ms for fetches of card copies' pieces, and was 1.1 ms landing in all (the frame line's "copying back" is its time; "settles" above are waits of other threads for it)` |
| 377 | 00:36:09-00:43:13 | `host: bytes of submissions' own sent up per frame (VICTORY_SEND_OWN): # MB i` | `2026-12-05T00:36:09.978290Z bytes of submissions' own sent up per frame (VICTORY_SEND_OWN): 0.0 MB in 0 runs, 0 words in scatters; 0.00 ms taking them out of the CPU sides` |
| 377 | 00:36:09-00:43:13 | `land: landing per frame (VICTORY_LAND=# # threads): which pieces to fetch # ` | `2026-12-05T00:36:09.978323Z landing per frame (VICTORY_LAND=1, 3 threads): which pieces to fetch 0.00 ms, then the fetches (the relay's line); looking through copies in the PC's memory 0.00 ms beside them and 0.00 ms more; merging what was fetched 0.00 ms (0.00 ms on all threads, 0 jobs), merging the others 0.00 ms (0.00 on all threads); of the threads' time 0.00 ms waiting for the title's bytes g` |
| 377 | 00:36:09-00:43:13 | `land: landed per frame: # pieces, # with a new byte; of their # pages of # K` | `2026-12-05T00:36:09.978340Z landed per frame: 0 pieces, 0 with a new byte; of their 0 pages of 4 KiB 0 with a new byte (0.0 MB), 0.0 MB in blocks of 32 bytes with one, 0.00 MB put as dwords; 0 pieces through a view of ours (VICTORY_LAND_BESIDE=1), 0 through the title's; 0 pages not there; asked for twice in a landing 0.0 MB; held already by an earlier fetch 0 pieces 0.0 MB (VICTORY_LAND_SKIP=0)` |
| 377 | 00:36:09-00:43:13 | `host: title buffer copies at their place in the lists, per frame (VICTORY_CO` | `2026-12-05T00:36:09.978382Z title buffer copies at their place in the lists, per frame (VICTORY_COPIES_IN_PLACE): 0.0 of 0.0 KB, 0.0 of them out of what shaders wrote; 0.00 copies into textures out of what shaders wrote` |
| 377 | 00:36:09-00:43:13 | `host::card_steps: steps done on the card instead of waiting for flights, per frame (VICT` | `2026-12-05T00:36:09.978391Z steps done on the card instead of waiting for flights, per frame (VICTORY_CARD_STEPS=1): 0.00 fills, 0.00 buffer copies, 0.0 KB; 0.00 submissions refused and waited` |
| 377 | 00:36:09-00:43:13 | `port: renderer port # (VICTORY_PORT_CONSTANTS=#): # regions of the title's g` | `2026-12-05T00:36:09.978399Z renderer port 1 (VICTORY_PORT_CONSTANTS=1): 1 regions of the title's graphics memory in place (185 MB), 1 title buffers and windows placed in them (no host copy, nothing sent up or fetched back for them); per frame on the CPU: 0 fills read out of them (0.0 KB), 0.0 buffer copies touching them (0.0 KB); since the start refused: 0 not one stretch of a section, 0 not commi` |
| 377 | 00:36:09-00:43:13 | `port_cbv: renderer port # (VICTORY_PORT_CBV=#) per frame: # tables' constant buf` | `2026-12-05T00:36:09.978408Z renderer port 5 (VICTORY_PORT_CBV=1) per frame: 1 tables' constant buffers read by the card in place (0.1 KB not copied, no step at submission); copied as before: 0 not in place, 0 not on 16 bytes; 0 title slots' constant buffers with a raw twin` |
| 377 | 00:36:09-00:43:13 | `host: title bytes put in under flights' shader writes per frame (VICTORY_LAT` | `2026-12-05T00:36:09.978417Z title bytes put in under flights' shader writes per frame (VICTORY_LATE_WAIT=2): 0 pages looked at, 0 changed runs, 0.00 MB` |
| 377 | 00:36:09-00:43:13 | `host: the card's clock per frame: nothing of ours queued # ms (the card abou` | `2026-12-05T00:36:09.978453Z the card's clock per frame: nothing of ours queued 466.4 ms (the card about 0% busy by this count), 2.2 ms of that while the submitting thread was working (the card idle behind us), the rest while the title had not submitted; the submitting thread stood waiting for the card 0.0 ms` |
| 77 | 00:36:14-00:43:12 | `host: host copies in the card's memory: # copies # MB, their bytes from befo` | `2026-12-05T00:36:14.076576Z host copies in the card's memory: 0 copies 0 MB, their bytes from before 0 MB; per frame: 0.0 MB sent up in 0 ranges, 0 pieces compared on the card, 0 of them fetched (0.0 MB) with 0.0 more waits for the card (0.0 ms)` |
| 77 | 00:36:14-00:43:12 | `host: # fps, # ms/frame (# preparing: copies # ms # MB, textures # ms # MB; ` | `2026-12-05T00:36:14.076585Z 30.0 fps, 33.3 ms/frame (0.2 preparing: copies 0.0 ms 0.0 MB, textures 0.0 ms 0.0 MB; 0.0 on the GPU; 0.0 copying back 0.0 MB), 1 draws/frame, dropped 0 without a host pipeline (887 being made) and 0 indirect; heap buffers 0.0 passes 0.0 ms; texture slots written so far: 120 placed, 70 of objects; textures picked by index: 62 uploaded so far (5 MB), 60 waiting, 0 passed` |
| 286 | 00:36:16-00:43:13 | `host: texture refreshes per frame, all threads: # ms, of them # ms waiting f` | `2026-12-05T00:36:16.109786Z texture refreshes per frame, all threads: 1.7 ms, of them 0.0 ms waiting for a texture another thread is refreshing, 0.0 ms asking the write watch and the guards, 0.5 ms waiting for title memory to hold still (the runtime remapping it); the rest is reading, hashing and detiling` |
| 300 | 00:36:34-00:43:13 | `descriptor: raw twins of buffer views made per frame (VICTORY_RAW_VIEWS=#: none): ` | `2026-12-05T00:36:34.511470Z raw twins of buffer views made per frame (VICTORY_RAW_VIEWS=0: none): 2, of them 0.0 that do not begin on 16 bytes (0.0 null)` |
| 262 | 00:36:39-00:43:13 | `host: title buffer copies recorded per frame: # of them # continue the one b` | `2026-12-05T00:36:39.644966Z title buffer copies recorded per frame: 0, of them 0 continue the one before (VICTORY_JOIN_COPIES=1 makes those one copy with it: now off)` |
| 248 | 00:38:16-00:43:13 | `shadow: buffer views off their copy's elements (they were refused and read zer` | `2026-12-05T00:38:16.445463Z buffer views off their copy's elements (they were refused and read zeros; VICTORY_VIEW_BYTES=0 refuses them again): 0.4 asked for per frame, 0.2 copies of their own bytes made per frame, 1 kept` |
| 251 | 00:38:16-00:43:13 | `land: blocks landed in beside the guards per frame: # # of them held by the ` | `2026-12-05T00:38:16.445594Z blocks landed in beside the guards per frame: 20, 20 of them held by the copy they were landed through, which takes them no more (VICTORY_LAND_TAKEN=1)` |
| 258 | 00:38:16-00:43:13 | `shadow: shader writes looked for on the CPU per frame: # MB compared in # rang` | `2026-12-05T00:38:16.445694Z shader writes looked for on the CPU per frame: 0.0 MB compared in 0 ranges of windows outside buffers (0.0 MB snapshotted), 6.6 MB in 65 ranges of title buffers' copies (6.4 MB snapshotted), of them 0.0 MB in copies of 1 MiB or more (VICTORY_CARD_BUFFERS_MIN_MB=1 would have the card look there)` |
| 251 | 00:38:16-00:43:13 | `host: our passes over copies in the card's memory per frame: # hash passes o` | `2026-12-05T00:38:16.445701Z our passes over copies in the card's memory per frame: 0 hash passes over 64 pieces after ranges were sent up (VICTORY_CARD_REHASH_RUNS=1 joins them: now off), 0 compare passes` |
| 29 | 00:38:23-00:43:11 | `memory: title memory by address: # pages (# MB) in # arenas, # copies in all; ` | `2026-12-05T00:38:23.878287Z title memory by address: 5 pages (0 MB) in 1 arenas, 4 copies in all; per frame 18 dispatches that read, 0 that build, 0.0 pages that had no copy, 0.0 pages turned down, 0.0 results brought back; 4 pages looked at, 11.2 KB changed, 0.0 packed structures (0 there), 0.07 ms; 3 windows; since the last line 0 KB of packed structures came and 0 of them went, and pages for co` |

(families with count < 5 omitted from table: 1 families, 1 messages)

parse failures (trigger text present but regex missed): {"fps": 0, "clock": 0, "settle": 0, "settle_ms": 0, "texref": 0, "relay": 0, "heapsync": 0, "heapjobs": 0, "sendown": 0, "land": 0, "findcopies": 0, "cardcopies": 0}

## 2-6. Per-window medians [p10-p90], in ms per frame unless stated

Notes: fps lines come every ~5 s; all other per-frame blocks come every ~1 s (each is the mean per frame over its own 1 s window). "exact pairing" = block within 0.5 s of an fps line (same meter_lines call).

### (i) whole file, t >= first+60 s

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 5.10 [2.36-30.00] n=69 |
| fps.ms_per_frame | 197.80 [33.30-420.42] n=69 |
| fps.preparing_cpu_ms | 70.40 [0.30-252.36] n=69 |
| fps.copies_ms | 28.40 [0.00-106.14] n=69 |
| fps.copies_mb | 72.00 [0.00-93.38] n=69 |
| fps.textures_ms | 5.40 [0.10-18.82] n=69 |
| fps.textures_mb | 19.30 [0.32-83.10] n=69 |
| fps.on_GPU_submit_wait_ms | 66.60 [0.00-127.12] n=69 |
| fps.copying_back_ms | 17.20 [0.00-20.56] n=69 |
| fps.copying_back_mb | 21.70 [0.00-21.90] n=69 |
| fps.draws | 7012.00 [2.80-8456.00] n=69 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 30.30 [21.26-92.38] n=69 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 32.17 [0.00-57.98] n=69 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 33.84 [0.90-56.09] n=69 |
| clock.card_idle_ms (nothing of ours queued) | 34.20 [22.83-154.17] n=334 |
| clock.card_busy_pct | 68.50 [3.00-86.00] n=334 |
| clock.idle_while_submitting_thread_working_ms | 25.90 [0.40-96.21] n=334 |
| clock.submit_thread_stood_waiting_card_ms | 66.60 [0.00-123.69] n=334 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 75.93 [1.24-94.29] n=334 |
| settle.submissions_sent_ahead_per_frame | 36.80 [4.00-42.50] n=334 |
| settle.settles_per_frame | 5.50 [0.00-7.20] n=334 |
| settle.ms_waiting_for_card_in_settles | 66.60 [0.00-123.69] n=334 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=334 |
| settle.settled_for_lists_in_the_air (count/frame) | 5.50 [0.00-7.20] n=334 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-0.00] n=334 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=334 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=334 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=334 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=334 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=334 |
| settle_ms.settle_ms: lists in the air | 66.60 [0.00-122.60] n=334 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=334 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=334 |
| texref.texture_refreshes_all_threads_ms | 10.40 [4.90-52.02] n=269 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=269 |
| texref.of_them_asking_write_watch_ms | 2.40 [1.60-3.20] n=269 |
| texref.of_them_waiting_title_memory_hold_still_ms | 1.10 [0.00-13.06] n=269 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 6.10 [2.20-24.60] n=269 |
| relay.relay_flights_per_frame | 37.00 [4.00-42.57] n=334 |
| relay.relay_landings | 16.20 [4.00-22.64] n=334 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 107.55 [1.00-154.92] n=334 |
| relay.relay_thread_fetch_wait_ms | 5.30 [0.00-7.60] n=334 |
| relay.relay_thread_landing_ms | 33.80 [0.00-58.97] n=334 |
| heapsync.heap_sync_changed_pages | 480.40 [7.00-732.48] n=334 |
| heapsync.heap_sync_ms (all threads) | 22.91 [0.51-32.62] n=334 |
| heapsync.heap_sync_ms_waited_for | 3.73 [0.13-7.07] n=334 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=334 |
| heapjobs.heap_jobs_comparing_ms | 9.25 [0.04-15.82] n=334 |
| heapjobs.heap_jobs_sorting_ms | 1.44 [0.00-2.20] n=334 |
| sendown.send_own_MB | 27.10 [0.00-28.00] n=334 |
| sendown.send_own_runs | 37.00 [0.00-47.70] n=334 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 2.41 [0.00-2.72] n=334 |
| land.land_merge_fetched_ms | 4.49 [0.00-5.25] n=334 |
| land.land_merge_fetched_allthreads_ms | 13.20 [0.00-15.30] n=334 |
| land.land_jobs | 123.00 [0.00-128.00] n=334 |
| land.land_merge_others_ms | 2.21 [0.00-2.97] n=334 |
| land.land_merge_others_allthreads_ms | 4.18 [0.00-5.46] n=334 |
| land.land_threads_the_rest_ms | 4.06 [0.00-27.94] n=334 |
| findcopies.finding_copies_in_lists_refreshes_ms | 0.76 [0.00-0.98] n=334 |
| cardcopies.card_copies_extra_waits | 1.00 [0.00-1.00] n=69 |
| cardcopies.card_copies_extra_wait_ms | 5.20 [0.00-8.32] n=69 |
| (blocks of clock in this window) n_blocks | 334 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 269 |

### (ii) fps lines 5.0-5.6 and blocks paired exactly (<=0.5 s) to them

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 5.30 [5.07-5.43] n=8 |
| fps.ms_per_frame | 188.40 [182.80-198.22] n=8 |
| fps.preparing_cpu_ms | 79.20 [51.43-100.83] n=8 |
| fps.copies_ms | 41.45 [18.01-63.18] n=8 |
| fps.copies_mb | 76.80 [62.06-89.58] n=8 |
| fps.textures_ms | 6.30 [3.61-9.92] n=8 |
| fps.textures_mb | 28.35 [10.88-54.69] n=8 |
| fps.on_GPU_submit_wait_ms | 83.55 [57.93-120.59] n=8 |
| fps.copying_back_ms | 19.65 [17.40-20.62] n=8 |
| fps.copying_back_mb | 21.75 [21.67-21.90] n=8 |
| fps.draws | 7491.50 [5879.90-8147.90] n=8 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 24.75 [18.70-29.05] n=8 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 44.82 [31.68-63.24] n=8 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 41.02 [26.27-54.23] n=8 |
| clock.card_idle_ms (nothing of ours queued) | 39.30 [25.25-60.73] n=8 |
| clock.card_busy_pct | 78.50 [67.80-87.30] n=8 |
| clock.idle_while_submitting_thread_working_ms | 27.90 [19.84-52.14] n=8 |
| clock.submit_thread_stood_waiting_card_ms | 83.55 [57.93-120.59] n=8 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 89.69 [69.25-93.82] n=8 |
| settle.submissions_sent_ahead_per_frame | 36.75 [31.29-41.84] n=8 |
| settle.settles_per_frame | 6.05 [5.71-7.09] n=8 |
| settle.ms_waiting_for_card_in_settles | 83.55 [57.93-120.59] n=8 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=8 |
| settle.settled_for_lists_in_the_air (count/frame) | 6.05 [5.71-7.06] n=8 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-4.95] n=8 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=8 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=8 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=8 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=8 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=8 |
| settle_ms.settle_ms: lists in the air | 83.55 [57.93-113.96] n=8 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=8 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=8 |
| texref.texture_refreshes_all_threads_ms | 9.20 [5.97-24.37] n=8 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=8 |
| texref.of_them_asking_write_watch_ms | 2.50 [1.74-6.89] n=8 |
| texref.of_them_waiting_title_memory_hold_still_ms | 1.35 [0.28-2.39] n=8 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 6.35 [3.21-14.88] n=8 |
| relay.relay_flights_per_frame | 37.20 [31.27-41.90] n=8 |
| relay.relay_landings | 16.70 [15.55-20.75] n=8 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 114.00 [100.96-145.37] n=8 |
| relay.relay_thread_fetch_wait_ms | 6.40 [5.50-8.50] n=8 |
| relay.relay_thread_landing_ms | 34.45 [31.03-47.36] n=8 |
| heapsync.heap_sync_changed_pages | 599.25 [353.95-713.63] n=8 |
| heapsync.heap_sync_ms (all threads) | 24.89 [16.58-30.88] n=8 |
| heapsync.heap_sync_ms_waited_for | 4.87 [2.93-6.69] n=8 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=8 |
| heapjobs.heap_jobs_comparing_ms | 12.03 [6.17-15.40] n=8 |
| heapjobs.heap_jobs_sorting_ms | 1.96 [1.19-2.41] n=8 |
| sendown.send_own_MB | 27.15 [26.94-27.84] n=8 |
| sendown.send_own_runs | 38.50 [33.40-44.90] n=8 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 2.54 [2.39-2.66] n=8 |
| land.land_merge_fetched_ms | 4.79 [4.32-5.27] n=8 |
| land.land_merge_fetched_allthreads_ms | 14.09 [12.73-15.55] n=8 |
| land.land_jobs | 124.50 [121.70-127.30] n=8 |
| land.land_merge_others_ms | 2.75 [2.21-2.98] n=8 |
| land.land_merge_others_allthreads_ms | 5.01 [4.17-5.32] n=8 |
| land.land_threads_the_rest_ms | 4.98 [3.21-18.32] n=8 |
| findcopies.finding_copies_in_lists_refreshes_ms | 0.77 [0.71-0.99] n=8 |
| cardcopies.card_copies_extra_waits | 1.00 [1.00-1.00] n=8 |
| cardcopies.card_copies_extra_wait_ms | 6.40 [5.50-8.50] n=8 |
| (blocks of clock in this window) n_blocks | 8 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 8 |

### (ii-b) blocks whose nearest fps line (<=2.6 s) is 5.0-5.6 (approximate)

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 5.30 [5.07-5.43] n=8 |
| fps.ms_per_frame | 188.40 [182.80-198.22] n=8 |
| fps.preparing_cpu_ms | 79.20 [51.43-100.83] n=8 |
| fps.copies_ms | 41.45 [18.01-63.18] n=8 |
| fps.copies_mb | 76.80 [62.06-89.58] n=8 |
| fps.textures_ms | 6.30 [3.61-9.92] n=8 |
| fps.textures_mb | 28.35 [10.88-54.69] n=8 |
| fps.on_GPU_submit_wait_ms | 83.55 [57.93-120.59] n=8 |
| fps.copying_back_ms | 19.65 [17.40-20.62] n=8 |
| fps.copying_back_mb | 21.75 [21.67-21.90] n=8 |
| fps.draws | 7491.50 [5879.90-8147.90] n=8 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 24.75 [18.70-29.05] n=8 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 44.82 [31.68-63.24] n=8 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 41.02 [26.27-54.23] n=8 |
| clock.card_idle_ms (nothing of ours queued) | 35.30 [19.94-76.24] n=40 |
| clock.card_busy_pct | 80.00 [63.90-89.00] n=40 |
| clock.idle_while_submitting_thread_working_ms | 27.30 [16.50-60.16] n=40 |
| clock.submit_thread_stood_waiting_card_ms | 82.60 [47.32-117.33] n=40 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 86.89 [70.43-93.66] n=40 |
| settle.submissions_sent_ahead_per_frame | 38.20 [30.77-42.22] n=40 |
| settle.settles_per_frame | 6.20 [5.49-7.30] n=40 |
| settle.ms_waiting_for_card_in_settles | 82.60 [47.32-117.33] n=40 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=40 |
| settle.settled_for_lists_in_the_air (count/frame) | 6.20 [5.49-7.21] n=40 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-0.00] n=40 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=40 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=40 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=40 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=40 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=40 |
| settle_ms.settle_ms: lists in the air | 82.60 [47.32-113.12] n=40 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=40 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=40 |
| texref.texture_refreshes_all_threads_ms | 9.20 [5.20-25.07] n=40 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=40 |
| texref.of_them_asking_write_watch_ms | 2.30 [1.60-4.02] n=40 |
| texref.of_them_waiting_title_memory_hold_still_ms | 0.90 [0.10-3.71] n=40 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 5.70 [2.97-18.53] n=40 |
| relay.relay_flights_per_frame | 38.20 [30.58-41.72] n=40 |
| relay.relay_landings | 16.60 [14.48-20.66] n=40 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 110.75 [82.72-144.22] n=40 |
| relay.relay_thread_fetch_wait_ms | 6.25 [4.89-8.95] n=40 |
| relay.relay_thread_landing_ms | 35.00 [27.49-58.60] n=40 |
| heapsync.heap_sync_changed_pages | 575.75 [386.48-730.75] n=40 |
| heapsync.heap_sync_ms (all threads) | 24.47 [16.90-31.40] n=40 |
| heapsync.heap_sync_ms_waited_for | 4.59 [2.48-7.67] n=40 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=40 |
| heapjobs.heap_jobs_comparing_ms | 11.27 [6.31-16.32] n=40 |
| heapjobs.heap_jobs_sorting_ms | 1.62 [1.17-2.40] n=40 |
| sendown.send_own_MB | 27.20 [26.79-28.30] n=40 |
| sendown.send_own_runs | 38.50 [32.90-46.10] n=40 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 2.45 [2.29-2.69] n=40 |
| land.land_merge_fetched_ms | 4.64 [4.25-5.28] n=40 |
| land.land_merge_fetched_allthreads_ms | 13.70 [12.50-15.24] n=40 |
| land.land_jobs | 124.00 [120.00-128.00] n=40 |
| land.land_merge_others_ms | 2.56 [1.99-3.12] n=40 |
| land.land_merge_others_allthreads_ms | 4.69 [3.81-5.47] n=40 |
| land.land_threads_the_rest_ms | 4.95 [2.78-23.24] n=40 |
| findcopies.finding_copies_in_lists_refreshes_ms | 0.82 [0.69-0.95] n=40 |
| cardcopies.card_copies_extra_waits | 1.00 [1.00-1.00] n=8 |
| cardcopies.card_copies_extra_wait_ms | 6.40 [5.50-8.50] n=8 |
| (blocks of clock in this window) n_blocks | 40 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 40 |

### (iv) slow part only: nearest fps line (<=2.6 s) < 15 fps, t >= first+60 s (drops the 30 fps city/loading)

| metric | median [p10-p90] n |
|---|---|
| fps.fps | 4.55 [2.11-6.59] n=52 |
| fps.ms_per_frame | 220.35 [152.51-467.48] n=52 |
| fps.preparing_cpu_ms | 76.70 [49.71-317.02] n=52 |
| fps.copies_ms | 35.50 [16.90-126.66] n=52 |
| fps.copies_mb | 81.70 [54.92-94.82] n=52 |
| fps.textures_ms | 7.30 [3.40-22.11] n=52 |
| fps.textures_mb | 32.65 [10.12-118.06] n=52 |
| fps.on_GPU_submit_wait_ms | 83.55 [28.13-129.74] n=52 |
| fps.copying_back_ms | 17.75 [15.92-20.80] n=52 |
| fps.copying_back_mb | 21.80 [21.40-21.90] n=52 |
| fps.draws | 7610.00 [4212.60-8799.70] n=52 |
| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | 27.80 [19.98-161.29] n=52 |
| fps.derived: on_GPU_wait / ms_per_frame (%) | 39.19 [13.80-60.14] n=52 |
| fps.derived: preparing_cpu / ms_per_frame (%) | 41.65 [25.71-60.02] n=52 |
| clock.card_idle_ms (nothing of ours queued) | 44.30 [20.82-191.30] n=245 |
| clock.card_busy_pct | 75.00 [45.00-87.00] n=245 |
| clock.idle_while_submitting_thread_working_ms | 33.80 [15.38-121.84] n=245 |
| clock.submit_thread_stood_waiting_card_ms | 81.50 [29.08-131.00] n=245 |
| clock.derived: idle_while_submitting_working / card_idle (%) | 84.73 [47.12-95.19] n=245 |
| settle.submissions_sent_ahead_per_frame | 38.40 [30.40-43.00] n=245 |
| settle.settles_per_frame | 6.00 [4.08-7.30] n=245 |
| settle.ms_waiting_for_card_in_settles | 81.50 [29.08-131.00] n=245 |
| settle.lists_in_air_limit(48) | 48.00 [48.00-48.00] n=245 |
| settle.settled_for_lists_in_the_air (count/frame) | 6.00 [4.08-7.30] n=245 |
| settle_ms.settle_ms: synchronous submission/present | 0.00 [0.00-0.00] n=245 |
| settle_ms.settle_ms: card had run them | 0.00 [0.00-0.00] n=245 |
| settle_ms.settle_ms: wait for memory value | 0.00 [0.00-0.00] n=245 |
| settle_ms.settle_ms: title memory changed under shader writes | 0.00 [0.00-0.00] n=245 |
| settle_ms.settle_ms: title memory read | 0.00 [0.00-0.00] n=245 |
| settle_ms.settle_ms: step of ours | 0.00 [0.00-0.00] n=245 |
| settle_ms.settle_ms: lists in the air | 81.40 [29.08-131.00] n=245 |
| settle_ms.settle_ms: bottom-of-pipe writes | 0.00 [0.00-0.00] n=245 |
| settle_ms.settle_ms: blocking fence wait | 0.00 [0.00-0.00] n=245 |
| texref.texture_refreshes_all_threads_ms | 10.80 [5.24-52.06] n=245 |
| texref.of_them_waiting_other_thread_ms | 0.00 [0.00-0.00] n=245 |
| texref.of_them_asking_write_watch_ms | 2.50 [1.80-3.30] n=245 |
| texref.of_them_waiting_title_memory_hold_still_ms | 1.10 [0.00-12.70] n=245 |
| texref.derived: rest (reading, hashing, detiling) = all - others, ms | 6.40 [2.64-24.76] n=245 |
| relay.relay_flights_per_frame | 38.30 [30.40-43.00] n=245 |
| relay.relay_landings | 18.10 [14.50-23.70] n=245 |
| relay.relay_thread_waited_card_nothing_to_land_ms | 117.70 [72.98-161.16] n=245 |
| relay.relay_thread_fetch_wait_ms | 5.80 [4.10-8.20] n=245 |
| relay.relay_thread_landing_ms | 37.10 [26.92-62.28] n=245 |
| heapsync.heap_sync_changed_pages | 606.20 [378.62-740.10] n=245 |
| heapsync.heap_sync_ms (all threads) | 25.24 [17.41-34.07] n=245 |
| heapsync.heap_sync_ms_waited_for | 4.48 [2.27-7.81] n=245 |
| heapjobs.heap_jobs_reading_ms | 0.00 [0.00-0.00] n=245 |
| heapjobs.heap_jobs_comparing_ms | 11.76 [6.93-16.20] n=245 |
| heapjobs.heap_jobs_sorting_ms | 1.69 [1.12-2.35] n=245 |
| sendown.send_own_MB | 27.40 [26.60-28.10] n=245 |
| sendown.send_own_runs | 39.00 [33.00-48.00] n=245 |
| sendown.send_own_ms_taking_out_of_CPU_sides | 2.45 [2.30-2.77] n=245 |
| land.land_merge_fetched_ms | 4.64 [4.23-5.48] n=245 |
| land.land_merge_fetched_allthreads_ms | 13.66 [12.42-15.93] n=245 |
| land.land_jobs | 125.00 [118.00-129.00] n=245 |
| land.land_merge_others_ms | 2.36 [1.98-3.06] n=245 |
| land.land_merge_others_allthreads_ms | 4.48 [3.74-5.61] n=245 |
| land.land_threads_the_rest_ms | 7.06 [2.41-32.09] n=245 |
| findcopies.finding_copies_in_lists_refreshes_ms | 0.82 [0.66-1.00] n=245 |
| cardcopies.card_copies_extra_waits | 1.00 [1.00-1.00] n=52 |
| cardcopies.card_copies_extra_wait_ms | 5.80 [3.83-8.58] n=52 |
| (blocks of clock in this window) n_blocks | 245 |
| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | 245 |

## 5-7. Presence checks (count of tracing messages matching; example)

| pattern | count | example |
|---|---|---|
| GPU_TIMING / gpu timing | 0 | absent (count 0) |
| per-shader GPU ms | 0 | absent (count 0) |
| list calls | 0 | absent (count 0) |
| outside our spans | 0 | absent (count 0) |
| bind: tables | 0 | absent (count 0) |
| user + kernel (thread CPU) | 0 | absent (count 0) |
| recording per frame | 0 | absent (count 0) |
| by thread | 0 | absent (count 0) |
| detile / detiling | 286 | `2026-12-05T00:36:16.109786Z texture refreshes per frame, all threads: 1.7 ms, of them 0.0 ms waiting for a texture another thread is refreshing, 0.0 ms asking the write watch and the guards, 0.5 ms waiting for title memory to hold still (the runtime remapping it); the rest is reading, hashing and detiling` |
| texture refreshes per frame, all threads | 286 | `2026-12-05T00:36:16.109786Z texture refreshes per frame, all threads: 1.7 ms, of them 0.0 ms waiting for a texture another thread is refreshing, 0.0 ms asking the write watch and the guards, 0.5 ms waiting for title memory to hold still (the runtime remapping it); the rest is reading, hashing and detiling` |
| texture refreshes that did not wait | 0 | absent (count 0) |
| preparing (fps line) | 77 | `2026-12-05T00:36:14.076585Z 30.0 fps, 33.3 ms/frame (0.2 preparing: copies 0.0 ms 0.0 MB, textures 0.0 ms 0.0 MB; 0.0 on the GPU; 0.0 copying back 0.0 MB), 1 draws/frame, dropped 0 without a host pipeline (887 being made) and 0 indirect; heap buffers 0.0 passes 0.0 ms; texture slots written so far: 120 placed, 70 of objects; textures picked by index: 62 uploaded so far (5 MB), 60 waiting, 0 passed` |
| prepare (other) | 0 | absent (count 0) |

fps lines total n=77; fps overall 5.40 [2.40-30.00] n=77; lines with 5.0<=fps<=5.6: 8
clock blocks total 377, exact-paired to an fps line: 77
consistency: (100*(1-idle/ms_per_frame_from_fps_line)) - reported busy% over exact pairs: -0.06 [-0.40-0.35] n=77
