#!/usr/bin/env python3
"""Independent Python replay of the v0.39 Sentinel Wave algorithms (no Rust toolchain needed).

Mirrors the unit-test scenarios of src/entropy_guard.rs, src/burn_clock.rs, src/thrash_guard.rs,
src/brownout.rs and the learned path-test ranking in src/autopilot.rs. It checks the algorithms
and the arithmetic of the tests, NOT Rust syntax or types. Run: python3 scripts/check_logic_ports_v39.py"""
import hmac, hashlib, sys

M=(1<<64)-1
def noise(n, seed):
    v=[]
    for _ in range(n):
        seed ^= seed>>12
        seed ^= (seed<<25)&M
        seed ^= seed>>27
        v.append(((seed*0x2545F4914F6CDD1D)&M)>>56)
    return bytes(v)
def printable(b): return 0x20<=b<=0x7e
def proto(p):
    if len(p)>=6 and p[0]==0x16 and p[1]==3 and p[2]<=4 and p[5]==1: return "tls"
    for m in [b"GET ",b"POST ",b"HEAD ",b"PUT ",b"CONNECT ",b"OPTIONS ",b"DELETE ",b"PATCH "]:
        if p.startswith(m): return "http"
    if p.startswith(b"SSH-"): return "ssh"
    return None
def analyze(p):
    if not p: return ("exempt",[])
    n=len(p); avg=sum(bin(b).count("1") for b in p)/n
    ratio=sum(1 for b in p if printable(b))/n
    pre=0
    for b in p:
        if printable(b): pre+=1
        else: break
    run=best=0
    for b in p:
        if printable(b): run+=1; best=max(best,run)
        else: run=0
    ex=[];strong=False
    if avg<=3.4: ex.append("pl"); strong|=avg<=3.2
    if avg>=4.6: ex.append("ph"); strong|=avg>=4.8
    if pre>=6: ex.append("pre"); strong|=pre>=8
    if ratio>0.5: ex.append("maj"); strong|=ratio>=0.55
    if best>20: ex.append("run"); strong|=best>=24
    if proto(p): ex.append("proto"); strong=True
    return ("exempt" if strong else "marginal" if ex else "suspicious", ex, avg, ratio, pre, best)
def cover(secret,salt,n):
    want=min(n,256); out=bytearray(); block=0
    while len(out)<want:
        d=hmac.new(secret,b"khaymali-cover-prefix-v1"+salt.to_bytes(8,"big")+block.to_bytes(4,"big"),hashlib.sha256).digest()
        for b in d:
            if len(out)<want: out.append(0x20+b%95)
        block+=1
    return bytes(out)
for s in [1,7,99,12345]:
    r=analyze(noise(900,s)); print("noise900",s,r); assert r[0]=="suspicious"
tls=bytes([0x16,3,1,2,0,1,0,1,0xfc,3,3]); assert analyze(tls)[0]=="exempt"
assert proto(b"GET / HTTP/1.1\r\n")=="http" and proto(b"SSH-2.0-OpenSSH_9.6\r\n")=="ssh"
f=cover(bytes([7]*32),1,8)+noise(900,42); r=analyze(f); print("prefix8",r); assert r[0]=="exempt" and r[4]>=8
w=cover(bytes([7]*32),1,6)+noise(900,43); r=analyze(w); print("prefix6",r); assert "pre" in r[1] and r[0] in("marginal","exempt")
assert analyze(bytes(64))[0]=="exempt" and analyze(bytes([255]*64))[0]=="exempt" and "ph" in analyze(bytes([255]*64))[1]
v=bytearray(noise(200,5))
for i in range(100,130): v[i]=ord('a')+(i%26)
r=analyze(bytes(v)); print("run",r); assert r[5]>=30 and "run" in r[1] and r[0]=="exempt"
fl=[noise(500,1),noise(500,2),b"GET / HTTP/1.1\r\n\r\n",cover(bytes([1]*16),0,12)+noise(500,3)]
res=[analyze(x)[0] for x in fl]; print(res)
assert res.count("suspicious")==2 and res.count("exempt")==2
assert cover(b"k",9,40)==cover(b"k",9,40) and cover(b"k",9,40)!=cover(b"k",10,40)
assert all(0x20<=x<=0x7e for x in cover(b"k",9,40)) and len(cover(b"k",1,100000))==256
print("ENTROPY PORT OK")

# ---------- burn_clock ----------
FLOOR=0.85
def km(obs):
    ev=sorted(obs,key=lambda o:(o[0], 0 if o[1] else 1))
    n=float(len(ev)); s=1.0; out=[]
    for t,b in ev:
        if b and n>0:
            s*= (n-1)/n; out.append((t,s))
        n-=1
    return out
def ok(obs): return sum(1 for o in obs if o[1])>=2 and len(obs)>=4
def safe(obs):
    if not ok(obs): return None
    for t,s in km(obs):
        if s<=FLOOR: return t
def risk(obs,age):
    if not ok(obs): return 0.0
    s=1.0
    for t,st in km(obs):
        if t<=age: s=st
        else: break
    return max(0,min(1,1-s))
B=[(600,True),(620,True),(640,True),(3600,False),(3600,False)]
assert safe(B)==600 and risk(B,100)<0.01 and risk(B,700)>0.5
assert safe([(500,True),(3600,False)]) is None
H=[(3600,False),(3600,False),(7200,False),(7200,False)]; assert safe(H) is None
R=[(1000,True)]*3+[(9000,False)]*2; assert safe(R)==1000
age=lambda a: a*100>=1000*80
assert not age(700) and age(800)
F=[(60,True),(70,True),(80,True),(90,True)]
frag=sum(1 for o in F if o[1])/len(F); assert frag>0.99 and -int(max(frag-0.5,0)*800)< -300
RT=[(600,True),(610,True),(620,True),(5000,False)]; assert safe(RT)==600
print("BURN OK")
# ---------- thrash_guard ----------
BASE=120; CAP=21600
def jit(prev,r):
    hi=min(max(prev,BASE)*3,CAP)
    if hi<=BASE: return BASE
    return BASE+ r%(hi-BASE+1)
for prev in [0,60,120,400,4000,21600,1000000]:
    for r in [0,1,17,999,123456,2**32-1]:
        s=jit(prev,r); assert BASE<=s<=CAP and s<=max(prev,BASE)*3
assert jit(400,1)!=jit(400,2)
assert jit(0,7)==127 and jit(120,5)==125
print("THRASH OK")
# ---------- brownout ----------
class S:
    def __init__(s): s.st="healthy";s.bg=0.;s.br=0.;s.bad=s.sev_t=s.calm=s.clean=0;s.since=0;s.ev=[0,0]
    @staticmethod
    def fin(x): return x if (x==x and abs(x)!=float('inf') and x>0) else 0.0
    def demand(s,t):
        return t['streams']>=2 or s.fin(t['up'])>=6.0 or s.fin(t['gp'])>=24.0
    def sev(s,t):
        gp,up,rtt=s.fin(t['gp']),s.fin(t['up']),s.fin(t['rtt']); n=0
        if s.demand(t) and s.bg>=50 and gp<0.2*s.bg:n+=1
        if t['streams']>=2 and gp<1.0 and up>=2.0:n+=1
        if s.br>0 and rtt>max(3*s.br,s.br+400):n+=1
        if s.fin(t['loss'])>=20:n+=1
        if s.fin(t['rst'])>=8:n+=1
        return n
    def obs(s,t,now):
        sv=s.sev(t); d=s.demand(t)
        if s.st=="healthy" and sv==0 and d:
            gp=s.fin(t['gp'])
            if gp>=24: s.bg= gp if s.bg<=0 else s.bg+0.05*(gp-s.bg)
            r=s.fin(t['rtt'])
            if r>0: s.br= r if s.br<=0 else s.br+0.05*(r-s.br)
        if sv>=1: s.bad+=1;s.clean=0
        else: s.bad=0;s.clean+=1
        if sv>=2: s.sev_t+=1;s.calm=0
        else: s.sev_t=0;s.calm+=1
        prev=s.st
        if prev=="healthy":
            nx="strangled" if s.sev_t>=6 else "degraded" if s.bad>=3 else "healthy"
        elif prev=="degraded":
            nx="strangled" if s.sev_t>=6 else "healthy" if s.clean>=8 else "degraded"
        else:
            nx="degraded" if s.calm>=4 else "strangled"
        if nx==prev: return None
        s.st=nx
        if nx=="degraded" and prev=="healthy": s.ev[0]+=1
        if nx=="strangled": s.ev[1]+=1; s.since=now
        return f"{prev} -> {nx}"
H=dict(gp=2000.,up=200.,rtt=120.,loss=.5,rst=0.,streams=6)
X=dict(gp=20.,up=30.,rtt=1500.,loss=5.,rst=1.,streams=6)
def warmed():
    s=S()
    for i in range(40): assert s.obs(H,1000+i*10) is None
    return s
s=warmed(); assert abs(s.bg-2000)<1 and abs(s.br-120)<1
idle=dict(gp=.5,up=.2,rtt=120.,loss=0.,rst=0.,streams=0)
s=warmed()
for i in range(200): assert s.obs(idle,5000+i*10) is None
assert s.st=="healthy" and s.sev(idle)==0
s=warmed(); assert s.demand(X) and s.sev(X)>=2
msgs=[];t=10000
for _ in range(8):
    m=s.obs(X,t)
    if m: msgs.append(m)
    t+=10
assert s.st=="strangled" and msgs==["healthy -> degraded","degraded -> strangled"] and t-s.since>0 and s.ev[1]==1
s=warmed(); before=(s.bg,s.br)
for i in range(60): s.obs(X,20000+i*10)
assert (s.bg,s.br)==before
s=warmed(); t=30000
for _ in range(10): s.obs(X,t);t+=10
assert s.st=="strangled"
for _ in range(4): s.obs(H,t);t+=10
assert s.st=="degraded"
for _ in range(8): s.obs(H,t);t+=10
assert s.st=="healthy"
s=warmed(); lossy=dict(gp=1800.,up=200.,rtt=120.,loss=30.,rst=0.,streams=6); assert s.sev(lossy)==1
for i in range(100): s.obs(lossy,40000+i*10)
assert s.st=="degraded"
s=S(); stall=dict(gp=0.,up=12.,rtt=0.,loss=25.,rst=0.,streams=4); assert s.sev(stall)==2
s=warmed(); inf=float('inf'); nan=float('nan')
junk=dict(gp=nan,up=inf,rtt=-5.,loss=nan,rst=-inf,streams=-3); assert s.obs(junk,99999) is None and s.st=="healthy"
print("BROWNOUT OK")

# ---------- learned path-test ranking (autopilot) ----------
def credit(q): return max(-500, min(500, int(q / 12)))
def rank(res, q, pen):
    good = []
    for a, r in res:
        if r is None: continue
        good.append((a, r - credit(q(a)) + (2000 if pen(a) else 0)))
    good.sort(key=lambda x: x[1]); return [a for a, _ in good]
assert credit(3000) == 250 and credit(-120) == -10 and credit(10**6) == 500
assert rank([("fast", 100), ("trusted", 250), ("dead", None)], lambda a: 3000 if a == "trusted" else 0, lambda a: False) == ["trusted", "fast"]
assert rank([("burnt", 100), ("clean", 900)], lambda a: 0, lambda a: a == "burnt")[0] == "clean"
assert rank([("burnt", 100), ("clean", 3500)], lambda a: 0, lambda a: a == "burnt")[0] == "burnt"
print("RANK OK")
print("check_logic_ports_v39: all Sentinel Wave suites PASSED.")
