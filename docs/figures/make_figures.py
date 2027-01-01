"""Rebuild every README figure from the crate's own output.

    python3 docs/figures/make_figures.py

Runs `cargo run --release --example proving_ground -- json` (a second or so after the
build) and draws the SVGs next to this file. Standard library only; svgkit.py draws.
"""

import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from svgkit import (AXIS, CRITICAL, GOOD, GRID, INK, INK2, PANEL, SERIES, WARN,  # noqa: E402
                    Svg, seq)

ROOT = os.path.dirname(os.path.dirname(HERE))
out = subprocess.run(
    ["cargo", "run", "--quiet", "--release", "--example", "proving_ground", "--", "json"],
    cwd=ROOT, check=True, capture_output=True, text=True).stdout
D = json.loads(out)


def save(svg, name):
    svg.save(os.path.join(HERE, name))
    print("wrote", name)


def th(n):
    return f"{n:,}"


# The four stream states. CHANGED takes the first series colour; the other three
# borrow the verdict colours they map to under Watch::claim_unchanged
# (accept, inconclusive, could-not-look), and every band carries its word.
STATE = {
    "CHANGED": (SERIES[0], "none", None),
    "UNCHANGED-CERTIFIED": (GOOD, "none", None),
    "INDETERMINATE": (WARN, "none", None),
    "NOT-REPORTING": ("#eeeeee", INK2, "4 3"),
}
SHORT = {"CHANGED": "CHANGED", "UNCHANGED-CERTIFIED": "UNCHANGED-CERTIFIED",
         "INDETERMINATE": "INDET.", "NOT-REPORTING": "NOT-REPORTING"}

# ------------------------------------------------------------ 1. the timeline
T = D["timeline"]
W, H = 900, 396
x0, x1 = 120, 870
end = T["end"]


def X(t):
    return x0 + t / end * (x1 - x0)


s = Svg(W, H, "One stream: sends, beacons, arrivals and the four states",
        f"A sender with staleness bound s = {T['s']} ms, latency bound L = {T['L']} ms, tick {T['tick']} ms "
        f"and {T['ppm']} ppm drift sends change frames and beacons; arrivals are stamped on the receiver's "
        "clock; the watch's state is shown as a band, and after the sender dies the stream turns "
        "NOT-REPORTING exactly when the newest arrival is older than s.")
s.text(24, 28, "One stream, sent and watched: a frame or a beacon at least every p, NOT-REPORTING after s", size=14,
       weight=600)
s.text(24, 48, f"s = {th(T['s'])} ms, L = {T['L']} ms, tick {T['tick']} ms, {T['ppm']} ppm, so p = {T['p']} ms "
       "(Liveness::new). Latencies vary in [0, L], so frames can reorder.", size=12, fill=INK2)
ys, yr, yb0, yb1, ya = 116, 212, 238, 268, 306
s.text(x0 - 12, ys + 4, "sender", size=12, fill=INK, anchor="end", weight=600)
s.text(x0 - 12, ys + 20, "own clock", size=11, fill=INK2, anchor="end")
s.text(x0 - 12, yr + 4, "receiver", size=12, fill=INK, anchor="end", weight=600)
s.text(x0 - 12, yr + 20, "arrivals", size=11, fill=INK2, anchor="end")
s.text(x0 - 12, (yb0 + yb1) / 2 + 4, "watch state", size=12, fill=INK, anchor="end", weight=600)
s.line(x0, ys, X(T["death"]), ys, stroke=AXIS, sw=2)
s.line(X(T["death"]), ys, x1, ys, stroke=AXIS, sw=1, dash="2 4")
s.line(x0, yr, x1, yr, stroke=AXIS, sw=2)
# arrows send -> arrival
for e in T["events"]:
    col = INK2
    if e["late"]:
        s.add(f'<line x1="{X(e["send"]):.1f}" y1="{ys + 7}" x2="{X(e["arrive"]):.1f}" y2="{yr - 7}" '
              f'stroke="{CRITICAL}" stroke-width="1.5" stroke-dasharray="3 3"/>')
    else:
        s.arrow(X(e["send"]), ys + 7, X(e["arrive"]), yr - 7, stroke=col, sw=1.2)
for e in T["events"]:
    if e["beacon"]:
        s.circle(X(e["send"]), ys, r=5, fill="#ffffff", stroke=INK, sw=2)
    else:
        s.circle(X(e["send"]), ys, r=5, fill=STATE[e["state"]][0], stroke="#ffffff", sw=2)
    s.circle(X(e["arrive"]), yr, r=3.5, fill=INK2 if not e["late"] else CRITICAL, stroke="#ffffff", sw=1.5)
# labels on the sender lane
bea = [e for e in T["events"] if e["beacon"]]
s.line(X(0), ys - 30, X(bea[0]["send"]), ys - 30, stroke=INK2, sw=1)
s.line(X(0), ys - 34, X(0), ys - 26, stroke=INK2)
s.line(X(bea[0]["send"]), ys - 34, X(bea[0]["send"]), ys - 26, stroke=INK2)
s.text((X(0) + X(bea[0]["send"])) / 2, ys - 36, f"p rounded up to a tick: {bea[0]['send']} ms", size=11, fill=INK2,
       anchor="middle")
ch = [e for e in T["events"] if not e["beacon"] and e["send"] > 0]
s.text(X(ch[0]["send"]) + 20, ys - 14, f"{len(ch)} change frames, {th(ch[0]['send'])}–{th(ch[-1]['send'])} ms",
       size=11, fill=INK2, anchor="middle")
late = [e for e in T["events"] if e["late"]]
if late:
    e = late[0]
    lx, ly = X(e["send"]) + 150, ys + 52
    s.line(X(e["arrive"]) + 2, yr - 6, lx - 4, ly + 4, stroke=INK2, sw=1)
    s.text(lx, ly, f"seq {e['seq']} overtaken by seq {e['seq'] + 1}:", size=11, fill=INK2)
    s.text(lx, ly + 15, "arrives late, counted and ignored", size=11, fill=INK2)
s.text(X(T["death"]), ys + 22, f"sender dies at {th(T['death'])} ms", size=11, fill=INK2, anchor="middle")
s.add(f'<path d="M{X(T["death"]) - 5:.1f},{ys - 5} l10,10 m0,-10 l-10,10" stroke="{CRITICAL}" stroke-width="2"/>')
# state band
for a, b, st in T["runs"]:
    fill, stroke, dash = STATE[st]
    extra = f'stroke-dasharray="{dash}"' if dash else ""
    s.rect(X(a), yb0, max(1.0, X(b + 1) - X(a)), yb1 - yb0, fill=fill, stroke=stroke, rx=3,
           sw=1 if dash else 0, extra=extra)
    wpx = X(b + 1) - X(a)
    word = st if wpx > 7.2 * len(st) else SHORT[st]
    if wpx > 6.6 * len(word):
        tc = INK if st in ("INDETERMINATE", "NOT-REPORTING") else "#ffffff"
        s.text((X(a) + X(b + 1)) / 2, (yb0 + yb1) / 2 + 4, word, size=11, fill=tc, anchor="middle", weight=600)
    elif wpx > 10:
        # too narrow: label below the band, CHANGED to the left, INDETERMINATE to the right
        mid = (X(a) + X(b + 1)) / 2
        right = st == "INDETERMINATE"
        s.line(mid, yb1 + 2, mid + (14 if right else -14), yb1 + 12, stroke=INK2, sw=1)
        s.text(mid + (17 if right else -17), yb1 + 18, st, size=11, fill=INK, anchor="start" if right else "end",
               weight=600)
# the staleness bound s after the newest arrival
last = max(e["arrive"] for e in T["events"] if not e["late"])
s.line(X(last), yr + 8, X(last), yb1 + 22, stroke=INK2, dash="3 3")
s.line(X(last + T["s"]), yb0 - 4, X(last + T["s"]), yb1 + 22, stroke=INK2, dash="3 3")
s.line(X(last), yb1 + 16, X(last + T["s"]), yb1 + 16, stroke=INK, sw=1.5)
s.text((X(last) + X(last + T["s"])) / 2, yb1 + 32, f"s = {th(T['s'])} ms on the receiver's clock after the newest arrival", size=11, fill=INK, anchor="middle")
# time axis
for t in range(0, end + 1, 500):
    s.line(X(t), ya + 14, X(t), ya + 18, stroke=AXIS)
    s.text(X(t), ya + 32, th(t), size=11, fill=INK2, anchor="middle")
s.line(x0, ya + 14, x1, ya + 14, stroke=AXIS)
s.text((x0 + x1) / 2, ya + 50, "time (ms); the sender's clock and the receiver's clock drawn on one axis", size=12,
       fill=INK2, anchor="middle")
# legend for the sender marks (they are not states)
s.circle(x1 - 290, 76, r=5, fill=SERIES[0], stroke="#ffffff")
s.text(x1 - 280, 80, "frame (fill = state it carries)", size=11, fill=INK2)
s.circle(x1 - 105, 76, r=5, fill="#ffffff", stroke=INK, sw=2)
s.text(x1 - 95, 80, "beacon", size=11, fill=INK2)
save(s, "timeline.svg")

# --------------------------------------------- 2. the free-silence horizon
Hz = D["horizon"]
delta, s_ = Hz["delta"], Hz["s"]
horizon = delta * Hz["rho_den"] / Hz["rho_num"]
reach = Hz["reach"]
amax = 2600
ymax = 80
s = Svg(760, 400, "The free-silence horizon",
        f"Certified radius around a held value against its age. The reach ring (Rate::reach) grows as rho times "
        f"age. Up to delta/rho = {horizon:.0f} ms it is at most delta = {delta} by the speed law alone; from there "
        f"to s = {s_} ms the beacons (a lease) keep the radius at delta; after s the stream is NOT-REPORTING and "
        "only the ring is left.")
s.text(24, 28, "Silence is free up to δ/ρ; beacons buy the stretch from δ/ρ to s", size=14, weight=600)
s.text(24, 48, f"δ = {delta} units, ρ = 1 unit per 10 ms (Rate::new(1, 10)), s = {th(s_)} ms; "
       "the radius the receiver can certify around the held value", size=12, fill=INK2)
px0, py0, px1, py1 = 80, 70, 730, 330
m = s.frame(px0, py0, px1, py1, (0, amax), (0, ymax), list(range(0, amax + 1, 400)), [0, 20, 40, 60, 80],
            xlabel="age of the held value (ms)", ylabel="radius (units)", xfmt=th)
# regions
xa, _ = m(0, 0)
xh, _ = m(horizon, 0)
xs, _ = m(s_, 0)
xe, _ = m(amax, 0)
s.rect(xa, py0, xh - xa, py1 - py0, fill="#eaf7ee", rx=0)
s.rect(xh, py0, xs - xh, py1 - py0, fill="#eef4fc", rx=0)
s.rect(xs, py0, xe - xs, py1 - py0, fill="#f3f3f3", rx=0)
s.text((xa + xh) / 2, py0 + 18, "free:", size=12, fill=INK, anchor="middle", weight=600)
s.text((xa + xh) / 2, py0 + 34, "physics alone", size=11, fill=INK2, anchor="middle")
s.text((xh + xs) / 2, py0 + 18, "bought by beacons (the lease)", size=12, fill=INK, anchor="middle", weight=600)
s.text((xs + xe) / 2, py0 + 18, "NOT-REPORTING", size=12, fill=INK, anchor="middle", weight=600)
s.text((xs + xe) / 2, py0 + 34, "no lease: ring only", size=11, fill=INK2, anchor="middle")
# redraw grid lines over the regions lightly
for t in [20, 40, 60, 80]:
    _, y = m(0, t)
    s.line(px0, y, px1, y, stroke=GRID)
# ring line, clipped to the plot
pts = [(a, r) for a, r in reach if r <= ymax]
s.poly([m(a, r) for a, r in pts], stroke=SERIES[1], sw=2, extra='stroke-dasharray="6 4"')
la, lr = pts[-1]
s.text(m(640, 62)[0], m(640, 62)[1], "reach ring: ceil(ρ · age)", size=12, fill=INK)
s.text(m(640, 62)[0], m(640, 62)[1] + 15, "(Rate::reach)", size=11, fill=INK2)
# certified radius: min(ring, delta) up to s, then the ring
cert = [(a, min(r, delta)) for a, r in reach if a <= s_]
s.poly([m(a, r) for a, r in cert], stroke=SERIES[0], sw=3)
after = [(a, r) for a, r in reach if a >= s_ and r <= ymax]
if after:
    s.poly([m(a, r) for a, r in after], stroke=SERIES[0], sw=3)
_, yd = m(0, delta)
s.text(m(1200, delta)[0], yd - 8, "certified radius min(ρ·age, δ) while the lease holds", size=12, fill=INK,
       anchor="middle")
s.line(px0, yd, px1, yd, stroke=INK2, dash="3 4")
s.text(px0 + 6, yd + 14, f"δ = {delta}", size=11, fill=INK2)
for x, lab in ((xh, f"δ/ρ = {horizon:.0f} ms"), (xs, f"s = {th(s_)} ms")):
    s.line(x, py0, x, py1, stroke=INK2, dash="3 4")
    s.text(x + 4, py1 - 8, lab, size=11, fill=INK2)
s.text(24, 388, "If s ≤ δ/ρ, beacons buy nothing the speed law did not already give (Proposition 3).",
       size=11, fill=INK2)
save(s, "horizon.svg")

# ------------------------------------------------------ 3. the reach ring
R = D["rings"]
show = [r for r in R if r[0] in (5, 10, 20, 30)]
s = Svg(760, 360, "The reach ring grows with age; the held value does not move",
        "Concentric reach rings around a held report at ages 5, 10, 20 and 30 minutes, at 85.5 yards per "
        "minute (Rate::new(171, 2)), from the crate's Rate::reach: 428, 855, 1,710 and 2,565 yards.")
s.text(24, 28, "A held report stays where it was seen; how far it could have gone grows with its age", size=14,
       weight=600)
s.text(24, 48, "85.5 yd/min (Rate::new(171, 2)); ring = ceil(age · rate), rounded up so it never understates",
       size=12, fill=INK2)
cx, cy = 230, 214
rmax = max(r[1] for r in show)
scale = 128 / rmax
for k, (age, rr) in enumerate(reversed(show)):
    t = 1 - k / (len(show))
    s.circle(cx, cy, r=round(rr * scale, 1), fill="none", stroke=seq(0.35 + 0.6 * (1 - k / len(show))), sw=2)
for age, rr in show:
    s.rect(cx - 22, cy - rr * scale - 8, 44, 15, fill="#ffffff", rx=3)
    s.text(cx, cy - rr * scale + 4, f"{age} min", size=11, fill=INK2, anchor="middle")
s.line(cx, cy, cx + 170, cy + 112, stroke=INK2, sw=1)
s.circle(cx, cy, r=5, fill=INK, stroke="#ffffff")
s.rect(cx + 172, cy + 105, 150, 30, fill="#ffffff", rx=3)
s.text(cx + 176, cy + 117, "held value:", size=11, fill=INK)
s.text(cx + 176, cy + 131, "it never moves", size=11, fill=INK2)
# table to the right, from the same output
tx = 470
s.text(tx, 92, "age (min)", size=12, fill=INK2, weight=600)
s.text(tx + 230, 92, "reach ring (yd)", size=12, fill=INK2, weight=600, anchor="end")
for k, (age, rr) in enumerate(R):
    y = 118 + k * 26
    s.line(tx, y + 8, tx + 230, y + 8, stroke=GRID)
    s.text(tx, y, str(age), size=12, fill=INK, mono=True)
    s.text(tx + 230, y, th(rr), size=12, fill=INK, mono=True, anchor="end")
s.text(tx, 118 + len(R) * 26 + 8, "Held::ring(now, rate, \"yd\") gives each as a", size=11, fill=INK2)
s.text(tx, 118 + len(R) * 26 + 24, "certificate of kind honest-silence/reach", size=11, fill=INK2)
save(s, "rings.svg")

# ------------------------------------------- 4. Proposition 6, the open question
P = D["prop6"]
pts = P["pts"]
s = Svg(760, 410, "How far the beacon gap can overrun s, by tick, under the two readings",
        f"Worst true gap from a send to the next arrival minus s, for s = {P['s']}, L = {P['L']}, "
        f"{P['ppm']} ppm and every tick from 1 to 480, using the crate's beacon_period(). Reading A (the tick "
        "wait in true time) never exceeds s. Reading B (the tick counted on the sender's slow clock) exceeds it "
        "by up to tick times ppm over (10^6 minus ppm).")
s.text(24, 28, "The open question: does the one-tick wait run on true time or on the sender's slow clock?", size=14,
       weight=600)
s.text(24, 48, f"worst gap − s with the crate's p, s = {P['s']}, L = {P['L']}, drift {th(P['ppm'])} ppm, "
       "every tick from 1 to 480", size=12, fill=INK2)
m = s.frame(84, 70, 640, 340, (0, 480), (-1.5, 4.5), [0, 80, 160, 240, 320, 400, 480], [-1, 0, 1, 2, 3, 4],
            xlabel="sender tick (time units)", ylabel="worst gap − s (units)", yfmt=lambda v: f"{v:g}")
_, y0 = m(0, 0)
s.line(84, y0, 640, y0, stroke=INK, sw=1.5)
s.text(646, y0 + 4, "= s", size=12, fill=INK)
s.poly([m(t, a) for t, a, b in pts], stroke=SERIES[0], sw=2)
s.poly([m(t, b) for t, a, b in pts], stroke=SERIES[1], sw=2)
tb, ab, bb = max(pts, key=lambda q: q[2])
s.circle(*m(tb, bb), r=4.5, fill=SERIES[1])
s.text(m(tb, bb)[0] - 8, m(tb, bb)[1] - 12, f"{bb:.2f} at tick {tb}", size=12, fill=INK, anchor="end")
s.text(m(470, pts[-1][2])[0] + 14, m(470, pts[-1][2])[1] + 20, "reading B", size=12, fill=INK, weight=600)
s.text(m(470, pts[-1][2])[0] + 14, m(470, pts[-1][2])[1] + 36, "tick on the", size=11, fill=INK2)
s.text(m(470, pts[-1][2])[0] + 14, m(470, pts[-1][2])[1] + 50, "slow clock", size=11, fill=INK2)
s.text(652, m(0, -0.6)[1] + 4, "reading A", size=12, fill=INK, weight=600)
s.text(652, m(0, -0.6)[1] + 20, "tick in true time", size=11, fill=INK2)
s.text(24, 396, "B − A = tick · ppm / (10⁶ − ppm) exactly, and A ≤ 0 is proven, so B's overrun is at most that. "
       "Which one the spec means is Casey's call.", size=11, fill=INK2)
save(s, "beacon_readings.svg")
