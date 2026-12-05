import sys,re
def check(path):
    s=open(path,encoding='utf-8').read()
    i=0;n=len(s);stack=[];line=1
    pairs={')':'(',']':'[','}':'{'}
    while i<n:
        c=s[i]
        if c=='\n': line+=1;i+=1;continue
        if s.startswith('//',i):
            j=s.find('\n',i); i=n if j<0 else j; continue
        if s.startswith('/*',i):
            depth=1;i+=2
            while i<n and depth:
                if s.startswith('/*',i): depth+=1;i+=2
                elif s.startswith('*/',i): depth-=1;i+=2
                else:
                    if s[i]=='\n': line+=1
                    i+=1
            continue
        m=re.match(r'b?r(#*)"',s[i:i+12])
        if m and (i==0 or not (s[i-1].isalnum() or s[i-1]=='_')):
            h=m.group(1); end='"'+h
            j=s.find(end,i+len(m.group(0)))
            if j<0: return f"{path}: unterminated raw string at line {line}"
            line+=s.count('\n',i,j); i=j+len(end); continue
        if c=='"' or (c=='b' and s.startswith('b"',i)):
            if c=='b': i+=1
            i+=1
            while i<n and s[i]!='"':
                if s[i]=='\\': i+=1
                if i<n and s[i]=='\n': line+=1
                i+=1
            i+=1; continue
        if c=="'":
            # char literal or lifetime
            m=re.match(r"'(\\.[^']*|[^\\'])'",s[i:i+12])
            if m: i+=len(m.group(0)); continue
            i+=1; continue
        if c in '([{': stack.append((c,line))
        elif c in ')]}':
            if not stack or stack[-1][0]!=pairs[c]:
                return f"{path}: mismatched {c} at line {line} (open: {stack[-1] if stack else None})"
            stack.pop()
        i+=1
    if stack: return f"{path}: unclosed {stack[-1]}"
    return None
bad=0
for p in sys.argv[1:]:
    r=check(p)
    if r: print(r); bad+=1
print("checked",len(sys.argv)-1,"files, problems:",bad)
