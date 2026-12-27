#!/usr/bin/env python3
"""Draws the Crabaret logo concepts. Run: python3 draw.py  -> concepts/*.svg"""
from math import cos, sin, radians, hypot
import os
INK, CORAL = '#14161A', '#FF5A3C'
f = lambda v: f'{v:.2f}'.rstrip('0').rstrip('.')
def pt(cx, cy, r, a): return cx + r*cos(radians(a)), cy + r*sin(radians(a))
def claw(cx, cy, R, look, half=36, k=.64):
    """A pincer: a round shape with a round bite; `look` is where it opens (degrees, y down)"""
    r = R*k; a, b = pt(cx, cy, R, look+half), pt(cx, cy, R, look-half)
    return f'<path d="M{f(a[0])} {f(a[1])}A{f(R)} {f(R)} 0 1 1 {f(b[0])} {f(b[1])}A{f(r)} {f(r)} 0 1 0 {f(a[0])} {f(a[1])}Z"/>'
def line(d, w): return f'<path d="{d}" fill="none" stroke="currentColor" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"/>'
def dot(x, y, r, extra=''): return f'<circle cx="{f(x)}" cy="{f(y)}" r="{f(r)}"{extra}/>'
def play(cx, cy, s, fill='#000', soft=8):
    """Rounded play triangle, optically centred"""
    return f'<path d="M{f(cx-s*.5)} {f(cy-s*.62)}L{f(cx+s*.62)} {f(cy)}L{f(cx-s*.5)} {f(cy+s*.62)}Z" fill="{fill}" stroke="{fill}" stroke-width="{soft}" stroke-linejoin="round"/>'
def hole(idn, body, cut): return f'<mask id="{idn}" maskUnits="userSpaceOnUse" x="0" y="0" width="256" height="256"><rect width="256" height="256" fill="#fff"/>{cut}</mask><g mask="url(#{idn})">{body}</g>'
def both(s): return s + f'<g transform="matrix(-1 0 0 1 256 0)">{s}</g>'

def show_crab():
    side = claw(52, 70, 36, -58) + line('M50 98Q48 128 70 142', 18) + line('M106 100V60', 14) + dot(106, 50, 15) + line('M62 186L34 198', 16) + line('M86 206L64 228', 16)
    body = '<path d="M40 152C40 110 80 92 128 92S216 110 216 152C216 194 176 216 128 216S40 194 40 152Z"/>'
    return both(side) + hole('p', body, play(127, 154, 52))
def c_crab():
    # The letter C is the crab: round body, open at the side like a pincer, eyes on stalks
    cx, cy, R, r, h = 124, 150, 88, 44, 34
    p = [pt(cx, cy, R, h), pt(cx, cy, R, -h), pt(cx, cy, r, -h*1.15), pt(cx, cy, r, h*1.15)]
    ring = f'M{f(p[0][0])} {f(p[0][1])}A{R} {R} 0 1 1 {f(p[1][0])} {f(p[1][1])}L{f(p[2][0])} {f(p[2][1])}A{r} {r} 0 1 0 {f(p[3][0])} {f(p[3][1])}Z'
    c = f'<path d="{ring}" stroke="currentColor" stroke-width="10" stroke-linejoin="round"/>'
    eyes = line('M96 74L88 38', 14) + dot(86, 28, 17) + line('M136 70L142 36', 14) + dot(144, 26, 17)
    return c + eyes + play(142, 150, 42, 'currentColor')
def hermit():
    phone = '<rect x="50" y="18" width="104" height="172" rx="22" transform="rotate(-16 102 104)"/>'
    screen = '<g transform="rotate(-16 102 104)"><rect x="64" y="34" width="76" height="140" rx="9" fill="#000"/></g>'
    p = '<g transform="rotate(-16 102 104)">' + play(102, 104, 40, 'currentColor') + '</g>'
    crab = '<path d="M112 206C112 172 140 156 170 160S214 184 210 208Z"/>' + line('M176 166L182 128', 11) + dot(184, 120, 12) + line('M198 172L212 140', 11) + dot(215, 132, 12)
    legs = line('M126 204L108 234', 14) + line('M156 206L148 238', 14) + line('M186 206L192 238', 14)
    keep = '<path d="M112 206C112 172 140 156 170 160S214 184 210 208Z" fill="#000" stroke="#000" stroke-width="18"/>'
    return hole('p', phone, screen + keep) + p + crab + legs + claw(230, 194, 24, -70)
def top_hat():
    hat = '<path d="M88 20Q128 10 168 20L161 92H95Z"/>'
    brim = line('M74 101Q128 117 182 101', 17)
    band = '<path d="M80 72Q128 82 176 72" stroke="#000" stroke-width="10" fill="none"/>'
    body = '<path d="M50 160C50 148 56 134 66 126Q128 144 190 126C200 134 206 148 206 160C206 200 172 220 128 220S50 200 50 160Z"/>'
    eyes = dot(103, 170, 13, ' fill="#000"') + dot(153, 170, 13, ' fill="#000"') + '<path d="M112 196Q128 208 144 196" stroke="#000" stroke-width="8" stroke-linecap="round" fill="none"/>'
    side = claw(34, 98, 30, -64) + line('M32 124Q32 150 58 158', 16) + line('M74 206L50 230', 15) + line('M100 218L90 240', 15)
    return hole('p', hat, band) + brim + hole('q', body, eyes) + both(side)
def signal():
    # Legs that are also the waves of a signal
    side = ''
    for r, w in ((70, 17), (102, 17)):
        a, b = pt(128, 128, r, 14), pt(128, 128, r, 62); side += line(f'M{f(a[0])} {f(a[1])}A{r} {r} 0 0 1 {f(b[0])} {f(b[1])}', w)
    side += line('M166 116Q196 112 200 84', 17) + claw(204, 60, 34, -122) + line('M144 92V68', 13) + dot(144, 58, 14)
    return both(side) + hole('p', dot(128, 128, 46), play(128, 128, 34))
def curtain():
    frame = '<rect x="16" y="20" width="224" height="216" rx="30"/>'
    cut = '<path d="M46 72A27.33 27.33 0 0 0 100.67 72A27.33 27.33 0 0 0 155.33 72A27.33 27.33 0 0 0 210 72C210 128 206 156 188 176Q204 196 206 212H50Q52 196 68 176C50 156 46 128 46 72Z" fill="#000"/>'
    crab = '<path d="M84 213C84 180 102 166 128 166S172 180 172 213Z"/>' + both(line('M115 172V146', 10) + dot(115, 138, 12))
    return hole('p', frame, cut) + crab
C = dict(a_show_crab=show_crab, b_hermit=hermit, c_c_crab=c_crab, d_top_hat=top_hat, e_signal=signal, f_curtain=curtain)

def word(x0=0, base=176, w=22, r=39):
    """crabaret, from circles and straight stems. Returns drawing and width"""
    y, x, o = base - r - w/2, x0 + w/2, ''
    top = y - r
    def circ(cx): return f'M{f(cx-r)} {f(y)}A{r} {r} 0 1 1 {f(cx+r)} {f(y)}A{r} {r} 0 1 1 {f(cx-r)} {f(y)}'
    gap = 15
    for ch in 'crabaret':
        if ch in 'ce':
            cx = x + r
            a, b = pt(cx, y, r, -44), pt(cx, y, r, 44)
            if ch == 'c': d, adv = f'M{f(a[0])} {f(a[1])}A{r} {r} 0 1 0 {f(b[0])} {f(b[1])}', 2*r - 6
            else: d, adv = f'M{f(cx-r)} {f(y)}H{f(cx+r)}A{r} {r} 0 1 0 {f(b[0])} {f(b[1])}', 2*r - 2
        elif ch == 'a': d, adv = circ(x+r) + f'M{f(x+2*r)} {f(top)}V{f(y+r)}', 2*r
        elif ch == 'b': d, adv = circ(x+r) + f'M{f(x)} {f(top-44)}V{f(y+r)}', 2*r
        elif ch == 'r': d, adv = f'M{f(x)} {f(top)}V{f(y+r)}M{f(x)} {f(y)}A{r} {r} 0 0 1 {f(x+r)} {f(top)}', r
        elif ch == 't': d, adv = f'M{f(x+16)} {f(top-30)}V{f(y+r-18)}A18 18 0 0 0 {f(x+34)} {f(y+r)}H{f(x+42)}M{f(x)} {f(top)}H{f(x+42)}', 42
        o += line(d, w); x += adv + w + gap - (8 if ch == 'r' else 0)
    return o, x - gap - w/2

def save(name, body, w=256, color=INK):
    open(f'concepts/{name}.svg', 'w').write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {f(w)} 256" width="{f(w)}" height="256" color="{color}" fill="{color}" role="img"><title>Crabaret</title>{body}</svg>\n')
if __name__ == '__main__':
    os.chdir(os.path.dirname(os.path.abspath(__file__))); os.makedirs('concepts', exist_ok=True)
    for n, fn in C.items():
        t, w = word(292)
        for end, color in (('', INK), ('-coral', CORAL)): save(n + end, fn(), color=color); save(n + '-lockup' + end, fn() + t, w + 8, color)
