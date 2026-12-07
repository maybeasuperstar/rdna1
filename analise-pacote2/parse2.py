"""Parser dos runs 2A/2B do Pacote 2.0. Uso: python3 -I parse2.py (le <k>.j no cwd: log UTF-16 -> UTF-8, sem ANSI, registros juntados, espacos normalizados)."""
import re, statistics as st
F = r'([\d.]+)'
def num(m, i): return float(m.group(i))
def load(k):
    blocks, fps, cur = [], [], {}
    for l in open(k + '.j', encoding='utf-8'):
        l = re.sub(r'\s+', ' ', l); t = l[:27]
        m = re.search(r'host: ([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing: copies ([\d.]+) ms ([\d.]+) MB, textures ([\d.]+) ms', l)
        if m:
            d = re.search(r', (\d+) draws/frame', l)
            fps.append(dict(t=t, fps=float(m[1]), ms=float(m[2]), prep=float(m[3]), copies=float(m[4]), tex=float(m[6]), draws=int(d[1]))); continue
        m = re.search(r"the card's clock per frame: nothing of ours queued ([\d.]+) ms \(the card about (\d+)% busy by this count\), ([\d.]+) ms of that while.*stood waiting for the card ([\d.]+) ms", l)
        if m:
            cur.update(t=t, idle=float(m[1]), busy=float(m[2]), behind=float(m[3]), stood=float(m[4])); blocks.append(cur); cur = {}; continue
        m = re.search(r"6b\): total ([\d.]+) \(the frame line's [\d.]+\);(.*?);? ?and parked at the ceiling.*?idled: ([\d.]+) ms", l)
        if m: cur['bystage'] = {a: float(b) for a, b in re.findall(r'(\w+) ([\d.]+)', m[2])}; continue
        m = re.search(r"work by stage, ms per frame \(idle card or not\): (.*)$", l)
        if m: cur['work'] = {a: float(b) for a, b in re.findall(r'(\w+) ([\d.]+)', m[1])}; continue
        if 'seca::sub: sweep() per frame' in l:
            m = re.search(r'sweep\(\) per frame.*?: ([\d.]+) calls, ([\d.]+) returned at the 1 s clock, ([\d.]+) full runs \(([\d.]+) behind flights without settling, ([\d.]+) settled the card first, ([\d.]+) ms in those\); the calls took ([\d.]+) ms in all \(inplace::tick ([\d.]+)\); a full run took ([\d.]+) ms on average, largest ([\d.]+)', l)
            if m: cur['sweep'] = dict(calls=num(m,1), full=num(m,3), nosettle=num(m,4), settled=num(m,5), all_ms=num(m,7), tick=num(m,8), run_ms=num(m,9), run_max=num(m,10))
            cur['sweep_blocks'] = {a: (float(b), float(c)) for a, b, c in re.findall(r'(?:, |: )([a-zA-Z_:+/\(\)\* ]+?) ([\d.]+) ms \(largest ([\d.]+), \d+x\)', l.split('blocks, per run:')[-1])}
            continue
        if "the batch's flushes per frame" in l:
            n = re.findall(r'([\d.]+)', l.split('last_refreshes/lists_steps):')[1])
            m = re.search(r"in the steps' loop \(title_written\) ([\d.]+) flushes with refreshes \(([\d.]+) a submission; ([\d.]+) calls had nothing\) took ([\d.]+) ms \(mean ([\d.]+) us, largest ([\d.]+) ms\); the final one ([\d.]+) flushes took ([\d.]+) ms \(mean ([\d.]+) us, largest ([\d.]+) ms\); ([\d.]+) refreshes entered flushes; nothing_new one at a time ([\d.]+) -> ([\d.]+) \(([\d.]+) ms\), ask_ahead ([\d.]+) times over ([\d.]+) ranges \(([\d.]+) ms\), ask_ahead_done ([\d.]+) ms, the refreshes one by one ([\d.]+) ms, refresh_textures ([\d.]+) ms for ([\d.]+) due \(([\d.]+)x\), fills ([\d.]+) ms \((\d+) done\), flush_one ([\d.]+) ms \(([\d.]+)x\), ask_once_end at the end ([\d.]+) ms; refresh_front all ([\d.]+) ms \(nothing_new when not left to the threads ([\d.]+) -> ([\d.]+) ([\d.]+) ms, ask_ahead ([\d.]+) ms, ask_ahead_done ([\d.]+) ms\), refresh_ahead ([\d.]+) ms", l)
            if m:
                k2 = 'loop_n loop_sub loop_quiet loop_ms loop_mean loop_max fin_n fin_ms fin_mean fin_max entered nn_in nn_out nn_ms ask_n ask_ranges ask_ms askdone_ms serial_ms tex_ms tex_due tex_n fill_ms fill_n one_ms one_n onceend_ms front_ms front_in front_out front_nn_ms front_ask_ms front_askdone_ms ahead_ms'.split()
                cur['flush'] = dict(zip(k2, [float(x) for x in m.groups()]))
            else: cur['flush_fail'] = l[:200]
            continue
        if 'work spread over the kept threads' in l:
            w = {}
            body = l.split('(Pacote 2.0):')[1]
            for part in body.split('; '):
                m = re.match(r" ?(.*?): ([\d.]+) calls of ([\d.]+) items, wall ([\d.]+) ms \(([\d.]+) ms a frame\), the jobs' sum ([\d.]+) ms, the longest job ([\d.]+) ms \(the straggler\), the first kept thread started (never|[\d.]+ us) after the call began, ([\d.]+) calls had no kept thread start a job", part)
                if m:
                    first = None if m[8] == 'never' else float(m[8].split()[0])
                    w[m[1]] = dict(calls=float(m[2]), items=float(m[3]), wall=float(m[4]), frame_ms=float(m[5]), sum=float(m[6]), longest=float(m[7]), first=first, nowork=float(m[9]))
            cur['wide'] = w; continue
        if "the lists' steps per frame" in l:
            m = re.search(r"([\d.]+) lists, (\d+) steps: (\d+) copy, (\d+) fill, (\d+) placed, (\d+) refresh, ([\d.]+) run, ([\d.]+) host, (\d+) gpu-write, (\d+) texture; a list's run_deferred ([\d.]+) ms in all \(mean (\d+) us\), prelude ([\d.]+) ms, runnable\(\) ([\d.]+) ms; copies \(estimated from one in 128, per frame\): (.*?); placed \(one in 32\): (.*?); refresh noted \(one in 64\): (.*?); gpu-write \(one in 32\): (.*?); run \(all\): pre ([\d.]+) ms, work\(\) ([\d.]+) ms, ask_once_end ([\d.]+) ms; host \(all\): ([\d.]+) ms; the textures' tail ([\d.]+) ms", l)
            if m:
                g = m.groups(); P = lambda s: {a: (float(b), float(c)) for a, b, c in re.findall(r'(.+?) ~([\d.]+) \(mean ([\d.]+) us\),? ?', s.strip())}
                cur['steps'] = dict(lists=float(g[0]), steps=float(g[1]), copy=float(g[2]), fill=float(g[3]), placed=float(g[4]), refresh=float(g[5]), run=float(g[6]), host=float(g[7]), gpuw=float(g[8]), tex=float(g[9]), rd_ms=float(g[10]), rd_mean=float(g[11]), prelude=float(g[12]), runnable=float(g[13]), copyparts=P(g[14]), placedparts=P(g[15]), refreshparts=P(g[16]), gpuparts=P(g[17]), run_pre=float(g[18]), run_work=float(g[19]), run_end=float(g[20]), host_ms=float(g[21]), tail=float(g[22]))
            else: cur['steps_fail'] = l[:200]
            continue
        if 'Shadow::update per frame' in l:
            m = re.search(r"([\d.]+) calls \(([\d.]+) around shader writes, ([\d.]+) gaps between those, ([\d.]+) update_free\); pending ~([\d.]+) ms \(mean ([\d.]+) us\), update_free ~([\d.]+) ms \(mean ([\d.]+) us\); pages merged under flights' writes: ([\d.]+) fused \(~([\d.]+) ms, mean ([\d.]+) us\), ([\d.]+) not \(compare ~([\d.]+) ms, mean ([\d.]+) us; copy of the runs ~([\d.]+) ms, mean ([\d.]+) us\)", l)
            if m:
                k2 = 'calls busy gaps free_calls pend_ms pend_us free_ms free_us fused fused_ms fused_us other cmp_ms cmp_us cp_ms cp_us'.split()
                cur['update'] = dict(zip(k2, [float(x) for x in m.groups()]))
            continue
        m = re.search(r"sub-timers' own cost.*?: ([\d.]+) spans a second at about (\d+) ns each .*? = about ([\d.]+) ms a frame", l)
        if m: cur['cost'] = (num(m, 1), num(m, 2), num(m, 3)); continue
    return blocks, fps
def attach(blocks, fps):
    out, prev = [], ''
    for f in fps:
        out.append((f, [b for b in blocks if prev < b['t'] <= f['t']])); prev = f['t']
    return out
def band(d): return '4-6k' if 4000 <= d < 6000 else '6-8k' if 6000 <= d < 8000 else '8k+' if d >= 8000 else None
def med(v): v = [x for x in v if x is not None]; return st.median(v) if v else float('nan')
