import glob, os, re, struct, sys, zlib
for f in glob.glob('shots/*.raw'):
    name, w, h = re.match(r'(.*)-(\d+)x(\d+)\.raw', os.path.basename(f)).groups()
    w, h = int(w), int(h)
    px = bytearray(open(f, 'rb').read())
    px[0::4], px[2::4] = px[2::4], px[0::4]
    px[3::4] = b'\xff' * (w * h)
    raw = b''.join(b'\0' + bytes(px[y * w * 4:(y + 1) * w * 4]) for y in range(h))
    chunk = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d))
    open(f'pictures-ci/{name}.png', 'wb').write(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(raw, 9)) + chunk(b'IEND', b''))
