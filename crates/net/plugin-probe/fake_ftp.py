# Minimal plain FTP server on 127.0.0.1 for the plugin upload test; logs commands + bytes.
import socket, sys, threading
port = int(sys.argv[1]); log = open(sys.argv[2], 'a')
def L(m): log.write(m + "\n"); log.flush()
def session(c):
    f = c.makefile('rb'); send = lambda m: c.sendall((m + "\r\n").encode())
    send("220 fake")
    data_srv = None
    while True:
        line = f.readline()
        if not line: break
        line = line.decode(errors='replace').strip(); cmd = line.split(' ')[0].upper()
        L("C: " + (line if cmd != 'PASS' else 'PASS <redacted>'))
        if cmd == 'USER': send("331 ok")
        elif cmd == 'PASS': send("230 logged in")
        elif cmd in ('TYPE', 'MODE', 'STRU', 'OPTS'): send("200 ok")
        elif cmd == 'PWD': send('257 "/"')
        elif cmd in ('CWD', 'MKD'): send("250 ok")
        elif cmd == 'SIZE': send("550 no")
        elif cmd in ('PBSZ', 'PROT'): send("200 ok")
        elif cmd == 'AUTH': send("504 no tls here")
        elif cmd in ('PASV', 'EPSV'):
            data_srv = socket.socket(); data_srv.bind(('127.0.0.1', 0)); data_srv.listen(1); p = data_srv.getsockname()[1]
            send("227 Entering Passive Mode (127,0,0,1,%d,%d)" % (p >> 8, p & 255) if cmd == 'PASV' else "229 Entering Extended Passive Mode (|||%d|)" % p)
        elif cmd == 'STOR':
            send("150 go"); d, _ = data_srv.accept(); n = 0
            while True:
                b = d.recv(65536)
                if not b: break
                n += len(b)
            d.close(); L("STOR received %d bytes" % n); send("226 done")
        elif cmd == 'QUIT': send("221 bye"); break
        else: send("502 not implemented")
    c.close()
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(('0.0.0.0', port)); s.listen(4)
while True:
    c, a = s.accept()
    if a[0] != '127.0.0.1': c.close(); continue
    L("accept"); threading.Thread(target=session, args=(c,), daemon=True).start()
