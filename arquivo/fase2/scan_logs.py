import re, sys, collections, csv, datetime, json, io

ANSI = re.compile(r'\x1b\[[0-9;]*m')
TS = re.compile(r'^(\d{4}-\d\d-\d\dT[\d:.]+Z)\s+(\w+)\s+(\S+?):\s(.*)$')
OUT = r'<user dir>'

FILES = {
    'A (run-belobug-f0.log)': r'D:\victory-data\run-belobug-f0.log',
    'B (run-belobug-f2-p21.log)': r'D:\victory-data\run-belobug-f2-p21.log',
}
PHASES_CSV = r'D:\victory-data\f0-phases.csv'


def parse_ts(s):
    s = s.rstrip('Z')
    d, t = s.split('T')
    y, mo, da = map(int, d.split('-'))
    hh, mm, ss = t.split(':')
    sec = float(ss)
    return datetime.datetime(y, mo, da, int(hh), int(mm), 0, tzinfo=datetime.timezone.utc).timestamp() + sec


def entries(path):
    """Yields [ts_str, level, target, message(joined continuation lines)] and counts raw lines."""
    cur = None
    with open(path, encoding='utf-16', errors='replace') as f:
        for l in f:
            l = ANSI.sub('', l).rstrip('\r\n')
            m = TS.match(l)
            if m:
                if cur:
                    yield cur
                cur = [m.group(1), m.group(2), m.group(3), m.group(4)]
            elif cur is not None:
                cur[3] += ' ' + l.strip()
        if cur:
            yield cur


def pct(v, p):
    v = sorted(v)
    if not v:
        return None
    k = (len(v) - 1) * p / 100.0
    lo = int(k)
    hi = min(lo + 1, len(v) - 1)
    return v[lo] + (v[hi] - v[lo]) * (k - lo)


def fmt(v):
    if not v:
        return 'absent (n=0)'
    return '%.2f [%.2f-%.2f] n=%d' % (pct(v, 50), pct(v, 10), pct(v, 90), len(v))


F = r'([\d.]+)'
SERIES = {
    'fps': (r'^' + F + r' fps, ' + F + r' ms/frame \(' + F + r' preparing: copies ' + F + r' ms ' + F + r' MB, textures ' + F +
            r' ms ' + F + r' MB; ' + F + r' on the GPU; ' + F + r' copying back ' + F + r' MB\), (\d+) draws/frame',
            ['fps', 'ms_per_frame', 'preparing_cpu_ms', 'copies_ms', 'copies_mb', 'textures_ms', 'textures_mb',
             'on_GPU_submit_wait_ms', 'copying_back_ms', 'copying_back_mb', 'draws']),
    'clock': (r"nothing of ours queued " + F + r" ms \(the card about (\d+)% busy by this count\), " + F +
              r" ms of that while the submitting thread was working.*?stood waiting for the card " + F + r" ms",
              ['card_idle_ms (nothing of ours queued)', 'card_busy_pct', 'idle_while_submitting_thread_working_ms',
               'submit_thread_stood_waiting_card_ms']),
    'settle': (r"submissions sent ahead per frame: " + F + r" in " + F + r" settles .*?, " + F +
               r" ms waiting for the card in them; settled for: .*?(\d+) lists in the air " + F + r",",
               ['submissions_sent_ahead_per_frame', 'settles_per_frame', 'ms_waiting_for_card_in_settles',
                'lists_in_air_limit(48)', 'settled_for_lists_in_the_air (count/frame)']),
    'settle_ms': (r"by what settled: a synchronous submission or present " + F + r" ms, the card had run them " + F +
                  r", a wait for a memory value " + F + r", title memory changed under shader writes " + F +
                  r", title memory read " + F + r", a step of ours " + F + r", lists in the air " + F +
                  r", bottom-of-pipe writes " + F + r", a blocking fence wait " + F,
                  ['settle_ms: synchronous submission/present', 'settle_ms: card had run them', 'settle_ms: wait for memory value',
                   'settle_ms: title memory changed under shader writes', 'settle_ms: title memory read', 'settle_ms: step of ours',
                   'settle_ms: lists in the air', 'settle_ms: bottom-of-pipe writes', 'settle_ms: blocking fence wait']),
    'texref': (r"texture refreshes per frame, all threads: " + F + r" ms, of them " + F +
               r" ms waiting for a texture another thread is refreshing, " + F + r" ms asking the write watch and the guards, " + F +
               r" ms waiting for title memory to hold still",
               ['texture_refreshes_all_threads_ms', 'of_them_waiting_other_thread_ms', 'of_them_asking_write_watch_ms',
                'of_them_waiting_title_memory_hold_still_ms']),
    'relay': (r"the relay per frame .*?: " + F + r" flights landed in " + F + r" landings by the thread that copies back.*?waited " + F +
              r" ms for the card with nothing to land and " + F + r" ms for fetches of card copies' pieces, and was " + F + r" ms landing in all",
              ['relay_flights_per_frame', 'relay_landings', 'relay_thread_waited_card_nothing_to_land_ms',
               'relay_thread_fetch_wait_ms', 'relay_thread_landing_ms']),
    'heapsync': (r"descriptor records the title copied into its heap as bytes.*?per frame " + F + r" changed heap pages,.*?, " + F +
                 r" ms \(" + F + r" ms waited for\)",
                 ['heap_sync_changed_pages', 'heap_sync_ms (all threads)', 'heap_sync_ms_waited_for']),
    'heapjobs': (r"on all threads " + F + r" ms reading pages, " + F + r" comparing \(in place: reading too\), " + F + r" sorting out",
                 ['heap_jobs_reading_ms', 'heap_jobs_comparing_ms', 'heap_jobs_sorting_ms']),
    'sendown': (r"bytes of submissions' own sent up per frame.*?: " + F + r" MB in (\d+) runs.*?; " + F + r" ms taking them out of the CPU sides",
                ['send_own_MB', 'send_own_runs', 'send_own_ms_taking_out_of_CPU_sides']),
    'land': (r"landing per frame .*?merging what was fetched " + F + r" ms \(" + F + r" ms on all threads, (\d+) jobs\), merging the others " + F +
             r" ms \(" + F + r" on all threads\).*?the rest " + F,
             ['land_merge_fetched_ms', 'land_merge_fetched_allthreads_ms', 'land_jobs', 'land_merge_others_ms',
              'land_merge_others_allthreads_ms', 'land_threads_the_rest_ms']),
    'findcopies': (r"of those, ms a frame: " + F + r" finding copies in the lists' refreshes", ['finding_copies_in_lists_refreshes_ms']),
    'cardcopies': (r"host copies in the card's memory: .*? with " + F + r" more waits for the card \(" + F + r" ms\)",
                   ['card_copies_extra_waits', 'card_copies_extra_wait_ms']),
}
COMPILED = {k: (re.compile(v[0]), v[1]) for k, v in SERIES.items()}

CATALOGUE_KEYS = ['per frame', 'fps', 'stood waiting', 'lists in the air', 'process memory']
ABSENT_PATTERNS = {
    'GPU_TIMING / gpu timing': r'gpu.?timing',
    'per-shader GPU ms': r'per shader|shader.*\bon the card\b.*ms',
    'list calls': r'list calls',
    'outside our spans': r'outside our spans',
    'bind: tables': r'bind: tables',
    'user + kernel (thread CPU)': r'ms user|ms kernel',
    'recording per frame': r'recording per frame',
    'by thread': r'by thread',
    'detile / detiling': r'detil',
    'texture refreshes per frame, all threads': r'texture refreshes per frame, all threads',
    'texture refreshes that did not wait': r'texture refreshes that did not wait',
    'preparing (fps line)': r'preparing:',
    'prepare (other)': r'\bprepar(e|ing)\b(?!:)',
}
ABSENT_RE = {k: re.compile(v, re.I) for k, v in ABSENT_PATTERNS.items()}


def mask(s):
    return re.sub(r'\d[\d.,]*', '#', s)


def scan(path):
    cat = collections.OrderedDict()
    pts = {k: [] for k in SERIES}
    unmatched = {k: [0, None] for k in SERIES}
    absent = {k: [0, None] for k in ABSENT_PATTERNS}
    first = last = None
    n_entries = 0
    trigger = {'fps': ' fps, ', 'clock': "card's clock", 'settle': 'submissions sent ahead', 'settle_ms': 'by what settled',
               'texref': 'texture refreshes per frame, all threads', 'relay': 'the relay per frame',
               'heapsync': 'descriptor records the title copied', 'heapjobs': "the heaps' records' jobs",
               'sendown': "bytes of submissions' own", 'land': 'landing per frame', 'findcopies': 'finding copies in the lists',
               'cardcopies': "host copies in the card's memory"}
    for e in entries(path):
        n_entries += 1
        ts = parse_ts(e[0])
        if first is None:
            first = ts
        last = ts
        msg = re.sub(r'\s+', ' ', e[3]).strip()
        low = msg.lower()
        if any(k in low for k in CATALOGUE_KEYS) or ('card' in low and 'busy' in low):
            key = e[2].replace('victory_gpu::','') + ': ' + mask(msg)[:70]
            c = cat.setdefault(key, [0, None, ts, ts])
            c[0] += 1
            c[3] = ts
            if c[1] is None:
                c[1] = (e[0] + ' ' + msg)[:400]
        for k, (rx, names) in COMPILED.items():
            if trigger[k] in msg:
                m = rx.search(msg)
                if m:
                    pts[k].append((ts, [float(x) for x in m.groups()]))
                else:
                    unmatched[k][0] += 1
                    if unmatched[k][1] is None:
                        unmatched[k][1] = msg[:400]
        for k, rx in ABSENT_RE.items():
            if rx.search(msg):
                absent[k][0] += 1
                if absent[k][1] is None:
                    absent[k][1] = (e[0] + ' ' + msg)[:400]
    return dict(cat=cat, pts=pts, unmatched=unmatched, absent=absent, first=first, last=last, n=n_entries)


def load_phases():
    ph = {}
    with open(PHASES_CSV, encoding='utf-8-sig') as f:
        for r in csv.DictReader(f):
            ph[r['event']] = parse_ts(r['utc'])
    out = []
    for i in range(1, 5):
        a = [v for k, v in ph.items() if k.startswith('phase%d_ready' % i)][0]
        b = ph['phase%d_end' % i]
        mb = [k for k in ph if k.startswith('phase%d_ready' % i)][0]
        out.append(('phase%d (%s)' % (i, mb.split('_')[-1]), a + 20, b, a))
    return out, ph


def nearest(pairs_ts, ts, maxd):
    # pairs_ts: sorted list of (t, fps)
    import bisect
    ts_list = [p[0] for p in pairs_ts]
    i = bisect.bisect_left(ts_list, ts)
    best = None
    for j in (i - 1, i):
        if 0 <= j < len(pairs_ts):
            d = abs(pairs_ts[j][0] - ts)
            if d <= maxd and (best is None or d < best[0]):
                best = (d, pairs_ts[j][1])
    return None if best is None else best[1]


def build_windows(res, phases):
    t0 = res['first']
    fpts = sorted((t, v[0]) for t, v in res['pts']['fps'])
    wins = []
    wins.append(('(i) whole file, t >= first+60 s', lambda t, fe, fn: t >= t0 + 60))
    wins.append(('(ii) fps lines 5.0-5.6 and blocks paired exactly (<=0.5 s) to them', lambda t, fe, fn: fe is not None and 5.0 <= fe <= 5.6))
    wins.append(('(ii-b) blocks whose nearest fps line (<=2.6 s) is 5.0-5.6 (approximate)', lambda t, fe, fn: fn is not None and 5.0 <= fn <= 5.6))
    wins.append(('(iv) slow part only: nearest fps line (<=2.6 s) < 15 fps, t >= first+60 s (drops the 30 fps city/loading)', lambda t, fe, fn: t >= t0 + 60 and fn is not None and fn < 15))
    if phases:
        for name, a, b, ready in phases:
            wins.append(('(iii) ' + name + ', ready+20 s .. end', (lambda a, b: lambda t, fe, fn: a <= t <= b)(a, b)))
    return fpts, wins


def main():
    out = io.StringIO()
    P = lambda *a: print(*a, file=out)
    phases, ph_raw = load_phases()
    for label, path in FILES.items():
        res = scan(path)
        P('\n\n# FILE %s\n' % label)
        P('entries (tracing messages, continuation lines joined): %d; span %s UTC -> %s UTC (%.0f s)' % (
            res['n'], datetime.datetime.utcfromtimestamp(res['first']).strftime('%H:%M:%S'),
            datetime.datetime.utcfromtimestamp(res['last']).strftime('%H:%M:%S'), res['last'] - res['first']))
        P('\n## 1. Catalogue of periodic families (keywords: per frame / fps / stood waiting / lists in the air / card+busy / process memory)\n')
        P('| count | first-last UTC | family (target: first 70 chars, numbers masked) | example (<=400 chars) |')
        P('|---|---|---|---|')
        agg = collections.OrderedDict()
        for k, (n, ex, a, b) in res['cat'].items():
            if n >= 5:
                P('| %d | %s-%s | `%s` | `%s` |' % (n, datetime.datetime.utcfromtimestamp(a).strftime('%H:%M:%S'),
                                                datetime.datetime.utcfromtimestamp(b).strftime('%H:%M:%S'), k.replace('|', '/'), ex.replace('|', '/').replace('`', "'")))
        small = [(k, v[0]) for k, v in res['cat'].items() if v[0] < 5]
        P('\n(families with count < 5 omitted from table: %d families, %d messages)' % (len(small), sum(n for _, n in small)))
        P('\nparse failures (trigger text present but regex missed): ' + json.dumps({k: v[0] for k, v in res['unmatched'].items()}))
        for k, v in res['unmatched'].items():
            if v[0]:
                P('  - unmatched example for %s: `%s`' % (k, v[1]))

        fpts, wins = build_windows(res, phases if label.startswith('A') else None)
        # attach fps to each point
        for sname in SERIES:
            res['pts'][sname] = [(t, v, nearest(fpts, t, 0.5) if sname != 'fps' else v[0], nearest(fpts, t, 2.6) if sname != 'fps' else v[0])
                                 for t, v in res['pts'][sname]]
        P('\n## 2-6. Per-window medians [p10-p90], in ms per frame unless stated\n')
        P('Notes: fps lines come every ~5 s; all other per-frame blocks come every ~1 s (each is the mean per frame over its own 1 s window). '
          '"exact pairing" = block within 0.5 s of an fps line (same meter_lines call).')
        for wname, pred in wins:
            P('\n### ' + wname + '\n')
            P('| metric | median [p10-p90] n |')
            P('|---|---|')
            for sname, (rx, names) in SERIES.items():
                rows = [(t, v, fe, fn) for t, v, fe, fn in res['pts'][sname] if pred(t, fe, fn)]
                for i, nm in enumerate(names):
                    if sname == 'fps' and nm in ('copies_mb', 'textures_mb', 'copying_back_mb'):
                        pass
                    vals = [r[1][i] for r in rows]
                    P('| %s.%s | %s |' % (sname, nm, fmt(vals)))
                if sname == 'fps':
                    # derived composition
                    rr = [r[1] for r in rows]
                    P('| fps.derived: ms_per_frame - preparing_cpu - on_GPU_wait (rest of frame) | %s |' % fmt([v[1] - v[2] - v[7] for v in rr]))
                    P('| fps.derived: on_GPU_wait / ms_per_frame (%%) | %s |' % fmt([100 * v[7] / v[1] for v in rr if v[1] > 0]))
                    P('| fps.derived: preparing_cpu / ms_per_frame (%%) | %s |' % fmt([100 * v[2] / v[1] for v in rr if v[1] > 0]))
                if sname == 'clock':
                    P('| clock.derived: idle_while_submitting_working / card_idle (%%) | %s |' % fmt([100 * r[1][2] / r[1][0] for r in rows if r[1][0] > 0]))
                if sname == 'texref':
                    P('| texref.derived: rest (reading, hashing, detiling) = all - others, ms | %s |' % fmt([r[1][0] - r[1][1] - r[1][2] - r[1][3] for r in rows]))
            # exact-pair-only derived: card idle fraction of the actual frame
            both = []
            for t, v, fe, fn in res['pts']['clock']:
                if pred(t, fe, fn) and fe is not None:
                    fl = [x for x in fpts if abs(x[0] - t) <= 0.5]
            P('| (blocks of clock in this window) n_blocks | %d |' % sum(1 for t, v, fe, fn in res['pts']['clock'] if pred(t, fe, fn)))
            P('| (blocks of texref in this window; absent block = <1.0 ms, the line is only written when all>=1.0) n | %d |' % sum(1 for t, v, fe, fn in res['pts']['texref'] if pred(t, fe, fn)))

        P('\n## 5-7. Presence checks (count of tracing messages matching; example)\n')
        P('| pattern | count | example |')
        P('|---|---|---|')
        for k, (n, ex) in res['absent'].items():
            P('| %s | %d | %s |' % (k, n, ('`' + ex.replace('|', '/').replace('`', "'") + '`') if ex else 'absent (count 0)'))
        # fps distribution overview
        fv = [v[0] for t, v, _, _ in res['pts']['fps']]
        P('\nfps lines total n=%d; fps overall %s; lines with 5.0<=fps<=5.6: %d' % (len(fv), fmt(fv), sum(1 for x in fv if 5.0 <= x <= 5.6)))
        # pairing rate
        P('clock blocks total %d, exact-paired to an fps line: %d' % (len(res['pts']['clock']), sum(1 for r in res['pts']['clock'] if r[2] is not None)))
        # consistency check clock vs fps for exact pairs
        diffs = []
        for t, v, fe, fn in res['pts']['clock']:
            if fe is not None:
                ms = [x for x in res['pts']['fps'] if abs(x[0] - t) <= 0.5]
                if ms:
                    ms = ms[0][1][1]
                    pctb = 100 * (1 - v[0] / ms) if ms > 0 else 0
                    diffs.append(pctb - v[1])
        P('consistency: (100*(1-idle/ms_per_frame_from_fps_line)) - reported busy%% over exact pairs: %s' % fmt(diffs))
    with open(OUT, 'w', encoding='utf-8') as f:
        f.write(out.getvalue())
    print('written', OUT, len(out.getvalue()))


main()
