# THROWAWAY. Runs inside the box: CPU% of every process over N seconds.
import os, sys, time
tck = os.sysconf('SC_CLK_TCK'); n = float(sys.argv[1])
def snap():
    d = {}
    for p in os.listdir('/proc'):
        if p.isdigit():
            try:
                st = open(f'/proc/{p}/stat').read(); r = st.rsplit(')', 1)
                f = r[1].split(); d[int(p)] = (st[st.index('(')+1:st.rindex(')')], int(f[11]) + int(f[12]))
            except Exception: pass
    return d
a = snap(); t = time.time(); time.sleep(n); b = snap(); dt = time.time() - t
out = [(100.0 * (b[p][1] - a[p][1]) / tck / dt, p, b[p][0]) for p in b if p in a]
out = [x for x in out if x[0] > 0.5]
print(' '.join(f'{c:.0f}%:{nm}({p})' for c, p, nm in sorted(out, reverse=True)))
