#!/usr/bin/env python3
"""Overview of all logo concepts: on dark, on light, small sizes, app icon. Writes logos.svg"""
import re, os
os.chdir(os.path.dirname(os.path.abspath(__file__)))
info=[('a_show_crab','A  Show crab','A crab that is a play button.'),('b_hermit','B  Hermit','A crab moves into an old phone.'),('c_c_crab','C  C crab','The first letter is the crab.'),('d_top_hat','D  Top hat','Crab + cabaret: the host of the show.'),('e_signal','E  Signal','Its legs are the Wi-Fi waves.'),('f_curtain','F  Curtain','The crab walks on stage.')]
count=0
def art(n,x,y,h,col):
    global count; count+=1; u=f'm{count}'
    s=open(f'concepts/{n}.svg').read(); b=re.sub(r'^<svg[^>]*>(<title>.*?</title>)?|</svg>\s*$','',s)
    b=re.sub(r'(id="|url\(#)([pq])',lambda m:m.group(1)+u+m.group(2),b)
    return f'<g transform="translate({x} {y}) scale({h/256})" fill="{col}" color="{col}">{b}</g>'
o=''; W,H=520,640
for i,(n,t,d) in enumerate(info):
    x,y=40+(i%3)*(W+30),40+(i//3)*(H+30)
    o+=f'<rect x="{x}" y="{y}" width="{W}" height="{H}" rx="26" fill="#0B0C0E"/><path d="M{x} {y+400}H{x+W}V{y+H-26}a26 26 0 0 1-26 26H{x+26}a26 26 0 0 1-26-26Z" fill="#fff"/>'
    o+=art(n,x+130,y+26,260,'#FF5A3C')+art(n+'-lockup',x+112,y+312,68,'#FFFFFF')
    o+=f'<text x="{x+30}" y="{y+452}" font-family="Noto Sans" font-weight="700" font-size="27" fill="#14161A">{t}</text><text x="{x+30}" y="{y+486}" font-family="Noto Sans" font-size="20" fill="#4a4e57">{d}</text>'
    for s_,dx in ((96,30),(48,160),(32,240),(16,304)): o+=art(n,x+dx,y+H-26-s_,s_,'#FF5A3C')
    o+=f'<rect x="{x+390}" y="{y+514}" width="100" height="100" rx="24" fill="#FF5A3C"/>'+art(n,x+405,y+529,70,'#0B0C0E')
w,h=40+3*(W+30)+10,40+2*(H+30)+10
open('logos.svg','w').write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}"><rect width="{w}" height="{h}" fill="#e9eaee"/>{o}</svg>')
