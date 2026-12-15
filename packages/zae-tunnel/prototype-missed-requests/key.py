import ctypes,ctypes.util,sys,time
X=ctypes.CDLL("libX11.so.6");T=ctypes.CDLL("libXtst.so.6")
X.XOpenDisplay.restype=ctypes.c_void_p;d=ctypes.c_void_p(X.XOpenDisplay(None))
X.XStringToKeysym.restype=ctypes.c_ulong
def code(n): return X.XKeysymToKeycode(d,ctypes.c_ulong(X.XStringToKeysym(n.encode())))
keys=sys.argv[1].split("+")
for k in keys: T.XTestFakeKeyEvent(d,code(k),1,0)
for k in reversed(keys): T.XTestFakeKeyEvent(d,code(k),0,0)
X.XSync(d,0)
