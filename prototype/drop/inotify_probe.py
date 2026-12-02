# THROWAWAY. Runs INSIDE the box: can this uid still create an inotify instance? (the agent needs one per session)
import ctypes, os, sys
libc = ctypes.CDLL('libc.so.6', use_errno=True)
fd = libc.inotify_init1(0)
if fd < 0: print('FAIL', os.strerror(ctypes.get_errno())); sys.exit(1)
os.close(fd); print('OK')
