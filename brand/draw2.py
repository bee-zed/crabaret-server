#!/usr/bin/env python3
"""Second batch: quieter ideas. Run: python3 draw2.py -> concepts/*.svg and logos2.svg"""
from draw import *
import re
def tri(pts, soft, fill='currentColor'):
    return '<path d="M' + 'L'.join(f'{f(x)} {f(y)}' for x, y in pts) + f'Z" fill="{fill}" stroke="{fill}" stroke-width="{soft}" stroke-linejoin="round"/>'
def cutline(d, w): return f'<path d="{d}" fill="none" stroke="#000" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"/>'
def pinch():
    t = tri([(52, 46), (52, 210), (208, 128)], 44)
    return hole('p', t, '<path d="M256 116C214 116 176 96 134 104C124 107 124 120 134 124C168 134 204 146 256 146Z" fill="#000"/>' + cutline('M150 122L118 196', 11))
def two_claws():
    d = dot(128, 128, 108)
    return hole('p', d, play(126, 128, 78, soft=12) + cutline('M150 74Q160 44 190 14', 14) + cutline('M92 190Q86 214 62 244', 14))
def closed_c():
    return hole('p', dot(126, 128, 108), play(116, 128, 84, soft=14) + '<path d="M160 120L250 106V150L160 136Z" fill="#000"/>')
def peek():
    t = tri([(66, 112), (66, 222), (190, 167)], 40)
    return t + line('M88 100V58', 14) + dot(88, 44, 18) + line('M130 124L139 72', 14) + dot(141, 58, 18)
def scallop():
    ax, ay, R, half, n = 214, 128, 156, 34, 5
    p = [pt(ax, ay, R, 180 - half + i*2*half/n) for i in range(n+1)]; r = hypot(p[1][0]-p[0][0], p[1][1]-p[0][1])/2*1.04
    d = f'M{f(ax)} {f(ay)}L{f(p[0][0])} {f(p[0][1])}' + ''.join(f'A{f(r)} {f(r)} 0 0 1 {f(x)} {f(y)}' for x, y in p[1:]) + 'Z'
    g = ''
    for i in range(1, n):
        a = 180 - half + i*2*half/n; q, w = pt(ax, ay, 62, a), pt(ax, ay, R-4, a); g += cutline(f'M{f(q[0])} {f(q[1])}L{f(w[0])} {f(w[1])}', 9)
    return hole('p', f'<path d="{d}" stroke="currentColor" stroke-width="22" stroke-linejoin="round"/>', g)
def hat_play():
    t = tri([(64, 122), (64, 222), (178, 172)], 44)
    hat = '<g transform="translate(-4 -7) rotate(-14 104 74)"><path d="M70 14Q104 6 138 14L132 72H76Z"/>' + line('M46 84Q104 100 162 84', 17) + '</g>'
    return hat + t
def phone_peek():
    # a square phone: 160 by 160
    ph = '<rect x="48" y="84" width="160" height="160" rx="32"/>'
    return hole('p', ph, '<rect x="67" y="103" width="122" height="122" rx="15" fill="#000"/>') + play(125, 164, 58, 'currentColor') + both(line('M98 92V46', 14) + dot(98, 32, 18))
def phone_small():
    # For 16 to 48 pixels: thicker, wider, and nothing thin enough to blur
    ph = '<rect x="44" y="80" width="168" height="168" rx="36"/>'
    return hole('p', ph, play(125, 164, 80, '#000', 10)) + both(line('M92 84V42', 22) + dot(92, 30, 24))
def claw_grip():
    # one claw on its arm: fixed finger, a joint, the moving finger, and the play button in its grip
    c = hole('p', claw(122, 122, 92, -58, 40, .60), cutline('M118 118L22 150', 12))
    return c + line('M104 206Q96 226 98 240', 34) + play(164, 62, 44, 'currentColor')
def word_c():
    t, w = word(0); s = 100/216
    rest = t[t.index('/>')+2:]
    return f'<g transform="translate({f(11+39-126*s)} {f(126-128*s)}) scale({f(s)})">{closed_c()}</g>{rest}', w
N = dict(g_pinch=pinch, h_two_claws=two_claws, i_closed_c=closed_c, j_peek=peek, k_scallop=scallop, l_hat_play=hat_play, m_phone_peek=phone_peek, n_claw_grip=claw_grip)
INFO = [('g_pinch','G  Pinch','A play button whose tip is a claw.'),('h_two_claws','H  Two claws','Two claws hold a play button.'),('i_closed_c','I  Closed C','Letter C, claw and play in one.'),('j_peek','J  Peek','A play button with crab eyes.'),('k_scallop','K  Shell','A seashell shaped like play.'),('l_hat_play','L  Showtime','A play button in a top hat.'),('m_phone_peek','M  Phone peek','The old phone wakes up.'),('n_claw_grip','N  Grip','One claw catches the play button.')]
count = 0
def art(n, x, y, h, col):
    global count; count += 1
    b = re.sub(r'^<svg[^>]*>(<title>.*?</title>)?|</svg>\s*$', '', open(f'concepts/{n}.svg').read()); b = re.sub(r'(id="|url\(#)([pq])', lambda m: f'{m.group(1)}z{count}{m.group(2)}', b)
    return f'<g transform="translate({x} {y}) scale({h/256})" fill="{col}" color="{col}">{b}</g>'
if __name__ == '__main__':
    os.chdir(os.path.dirname(os.path.abspath(__file__)))
    for n, fn in N.items():
        t, w = word(284)
        for end, color in (('', INK), ('-coral', CORAL)): save(n + end, fn(), color=color); save(n + '-lockup' + end, fn() + t, w + 8, color)
    save('m_phone_peek-small-coral', phone_small(), color=CORAL)
    b, w = word_c(); save('i_closed_c-wordmark', b, w + 8)
    o, W, H = '', 440, 610
    for i, (n, t, d) in enumerate(INFO):
        x, y = 36 + i % 4*(W+26), 36 + i//4*(H+26)
        o += f'<rect x="{x}" y="{y}" width="{W}" height="{H}" rx="26" fill="#0B0C0E"/><path d="M{x} {y+385}H{x+W}V{y+H-26}a26 26 0 0 1-26 26H{x+26}a26 26 0 0 1-26-26Z" fill="#fff"/>'
        o += art(n, x+95, y+24, 250, CORAL) + art(n + '-lockup', x+78, y+302, 64, '#FFFFFF')
        o += f'<text x="{x+26}" y="{y+432}" font-family="Noto Sans" font-weight="700" font-size="26" fill="#14161A">{t}</text><text x="{x+26}" y="{y+464}" font-family="Noto Sans" font-size="19" fill="#4a4e57">{d}</text>'
        for s_, dx in ((88, 24), (48, 130), (32, 196), (16, 246)): o += art(n, x+dx, y+H-24-s_, s_, CORAL)
        o += f'<rect x="{x+312}" y="{y+484}" width="102" height="102" rx="25" fill="{CORAL}"/>' + art(n, x+329, y+501, 68, '#0B0C0E')
    y = 36 + 2*(H+26); FW = 4*(W+26)-26
    o += f'<rect x="36" y="{y}" width="{FW}" height="250" rx="26" fill="#0B0C0E"/>' + art('i_closed_c-wordmark', 90, y+18, 210, '#FFFFFF') + f'<text x="1010" y="{y+118}" font-family="Noto Sans" font-weight="700" font-size="30" fill="#fff">I, as a name without a symbol</text><text x="1010" y="{y+156}" font-family="Noto Sans" font-size="21" fill="#b9bdc6">The first letter does the work of the logo.</text>'
    w, h = FW + 72, y + 250 + 36
    open('logos2.svg', 'w').write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}"><rect width="{w}" height="{h}" fill="#e9eaee"/>{o}</svg>'); print(w, h)
