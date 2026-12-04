# Minimal MQTT 3.1.1 broker for the plugin signing test: accepts one client on 127.0.0.1,
# acks CONNECT/SUBSCRIBE/PUBLISH(qos1)/PINGREQ and logs every PUBLISH payload (redacted).
import socket, sys, re, threading
port = int(sys.argv[1]); out = open(sys.argv[2], 'a')
canned = open(sys.argv[3]).readline().strip() if len(sys.argv) > 3 else None
def enc_len(n):
    o = b''
    while True:
        b = n % 128; n //= 128
        o += bytes([b | (128 if n else 0)])
        if not n: return o
def pub(c, topic, payload):
    t = topic.encode(); p = payload.encode(); body = len(t).to_bytes(2, 'big') + t + p
    c.sendall(b'\x30' + enc_len(len(body)) + body)
def rl(c):
    m, v, s = 1, 0, 0
    while True:
        b = c.recv(1)
        if not b: raise EOFError
        v += (b[0] & 127) * m; m *= 128
        if not b[0] & 128: return v
def rd(c, n):
    d = b''
    while len(d) < n:
        x = c.recv(n - len(d))
        if not x: raise EOFError
        d += x
    return d
def red(s):
    return re.sub(r'"(sign_string|access_code|password|url_enc|param_enc)"\s*:\s*"[^"]*"', lambda m: '"%s":"<redacted:%d>"' % (m.group(1), len(m.group(0))), s)
def handle(c):
    try:
        while True:
            h = rd(c, 1)[0]; n = rl(c); body = rd(c, n); t = h >> 4
            if t == 1:
                out.write("CONNECT %d bytes\n" % n); c.sendall(b'\x20\x02\x00\x00')
            elif t == 8:
                pid = body[:2]; topics = body[2:]
                out.write("SUBSCRIBE %r\n" % topics[2:2 + int.from_bytes(topics[:2], 'big')]); c.sendall(b'\x90\x03' + pid + b'\x00')
            elif t == 3:
                qos = (h >> 1) & 3; tl = int.from_bytes(body[:2], 'big'); topic = body[2:2 + tl].decode(); rest = body[2 + tl:]
                if qos: pid = rest[:2]; rest = rest[2:]; c.sendall(b'\x40\x02' + pid)
                txt = rest.decode('utf-8', 'replace')
                out.write("PUBLISH qos=%d topic=%s payload=%s\n" % (qos, topic, red(txt)))
                if 'app_cert_list' in txt:
                    import json as _j
                    seq = _j.loads(txt)['security']['sequence_id']
                    pub(c, topic.replace('/request', '/report'), _j.dumps({"security": {"command": "app_cert_list", "sequence_id": seq, "type": "app", "cert_ids": ["5f0602627692c4fe78a967b56f868b0aCN=GLOF3813734089.bambulab.com"]}}))
                    out.write('sent app_cert_list reply\n')
                if 'app_cert_install' in txt:
                    import json as _j
                    seq = _j.loads(txt)['security']['sequence_id']
                    pub(c, topic.replace('/request', '/report'), _j.dumps({"security": {"command": "app_cert_install", "sequence_id": seq, "result": "SUCCESS", "printer_cert": open(sys.argv[4] if len(sys.argv) > 4 else 'printer_leaf.pem').read()}}))
                    out.write('sent app_cert_install reply\n')
                if canned and 'pushall' in txt:
                    pub(c, topic.replace('/request', '/report'), canned); out.write('sent canned push_status\n')
            elif t == 12:
                c.sendall(b'\xd0\x00')
            elif t == 14:
                break
            out.flush()
    except EOFError:
        pass
    out.write("client closed\n"); out.flush()
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(('127.0.0.1', port)); s.listen(4)
while True:
    c, a = s.accept(); out.write("accept %s\n" % (a,)); out.flush(); threading.Thread(target=handle, args=(c,), daemon=True).start()
