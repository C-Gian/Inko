#!/usr/bin/env python3
"""Stampa verso ippeveprinter (CUPS) e rilegge i file con la libreria raster di CUPS:
un controllo indipendente dal codice di Inko e dal simulatore. Uso: prova-ippeveprinter.py"""
import ctypes, ctypes.util, glob, json, os, shutil, struct, subprocess, sys, tempfile, time

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
tmp = tempfile.mkdtemp(prefix='inko-ippeve-')
RED, GREEN, BLUE = (220, 30, 40), (20, 150, 60), (30, 70, 200)

def make_pdf(path, landscape=False):
    w, h = (842, 595) if landscape else (595, 842)
    objs, kids = ['<< /Type /Catalog /Pages 2 0 R >>', ''], []
    for c in (RED, GREEN, BLUE):
        s = '%.4f %.4f %.4f rg 100 %d 100 100 re f' % (*[v / 255 for v in c], h - 200)
        objs.append(f'<< /Length {len(s)} >>\nstream\n{s}\nendstream')
        objs.append(f'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {len(objs)} 0 R /Resources << >> >>')
        kids.append(f'{len(objs)} 0 R')
    objs[1] = f"<< /Type /Pages /Count 3 /Kids [{' '.join(kids)}] >>"
    o, off = b'%PDF-1.4\n', []
    for i, b in enumerate(objs):
        off.append(len(o)); o += f'{i+1} 0 obj\n{b}\nendobj\n'.encode()
    x = len(o)
    o += f'xref\n0 {len(objs)+1}\n0000000000 65535 f \n'.encode() + b''.join(b'%010d 00000 n \n' % f for f in off)
    o += f'trailer\n<< /Size {len(objs)+1} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF'.encode()
    open(path, 'wb').write(o)

cups = ctypes.CDLL(ctypes.util.find_library('cups'))
img = cups
if not hasattr(cups, 'cupsRasterOpen'):
    img = ctypes.CDLL(ctypes.util.find_library('cupsimage'))
img.cupsRasterOpen.restype = ctypes.c_void_p
img.cupsRasterReadHeader2.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
img.cupsRasterReadPixels.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_uint]

def read_raster(path):
    fd = os.open(path, os.O_RDONLY)
    r, pages = img.cupsRasterOpen(fd, 0), []
    assert r, 'file raster non riconosciuto da CUPS'
    h = ctypes.create_string_buffer(1796)
    while img.cupsRasterReadHeader2(r, h):
        n = lambda o: struct.unpack_from('=I', h.raw, o)[0]
        w, ht, bpl, bpp = n(372), n(376), n(392), n(388)
        data = ctypes.create_string_buffer(bpl)
        rows = []
        for _ in range(ht):
            assert img.cupsRasterReadPixels(r, data, bpl) == bpl, 'righe mancanti'
            rows.append(data.raw[:bpl])
        pages.append(dict(w=w, h=ht, dpi=n(276), bpp=bpp, cs=n(400), total=n(452), rows=rows))
    os.close(fd)
    return pages

def box(p):
    k = p['bpp'] // 8
    ys = [y for y, r in enumerate(p['rows']) if min(r) < 200]
    xs = [x for x in range(p['w']) if min(p['rows'][(ys[0] + ys[-1]) // 2][x*k:x*k+k]) < 200]
    y, x = (ys[0] + ys[-1]) // 2, (xs[0] + xs[-1]) // 2
    return xs[0], ys[0], xs[-1] + 1, ys[-1] + 1, tuple(p['rows'][y][x*k:x*k+k])

make_pdf(f'{tmp}/v.pdf'); make_pdf(f'{tmp}/o.pdf', True)
cases = [
    ('verticale', 'v.pdf', {'copies': 2}, 6, [RED, GREEN, BLUE] * 2),
    ('orizzontale', 'o.pdf', {'pages': '2-3'}, 2, [GREEN, BLUE]),
    ('grigi', 'v.pdf', {'color': False, 'quality': 'high'}, 3, None),
    ('fronte-retro', 'v.pdf', {'sides': 'auto'}, 4, [RED, GREEN, BLUE, None]),
]
def run(n, case):
    name, pdf, opt, count, colors = case
    d = f'{tmp}/{name}'; os.mkdir(d); port = 8900 + n
    fmt = 'image/pwg-raster'
    extra = ['-2'] if opt.get('sides') == 'auto' else []
    p = subprocess.Popen(['ippeveprinter', '-k', '-d', d, '-n', 'localhost', '-p', str(port), '-f', fmt, '-s', '10,10', *extra, f'Prova {name}'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env={**os.environ, 'LD_PRELOAD': os.environ.get('IPPEVE_PRELOAD', '')})
    try:
        time.sleep(1)
        r = subprocess.run([f'{root}/target/debug/examples/stampa', f'127.0.0.1:{port}', f'{tmp}/{pdf}', json.dumps(opt)], capture_output=True, text=True, timeout=90)
        assert r.returncode == 0, r.stdout + r.stderr
        files = glob.glob(f'{d}/*.pwg') + glob.glob(f'{d}/*.ras') + glob.glob(f'{d}/*.prn')
        files = files or [f for f in glob.glob(f'{d}/**', recursive=True) if os.path.isfile(f)]
        assert len(files) == 1, files
        pages = read_raster(files[0])
        assert len(pages) == count, f'{len(pages)} pagine invece di {count}'
        for i, pg in enumerate(pages):
            k = pg['dpi'] / 72
            assert abs(pg['w'] / pg['h'] - 210 / 297) < 0.02 or abs(pg['w'] / pg['h'] - 8.5 / 11) < 0.02
            assert pg['total'] == count
            if colors and colors[i] is None:
                assert all(min(r) == 255 for r in pg['rows']); continue
            x0, y0, x1, y1, c = box(pg)
            assert abs((x1 - x0) - (y1 - y0)) <= 2, 'proporzioni alterate'
            assert 0.85 * 100 * k < x1 - x0 <= 100 * k + 1, (x1 - x0, 100 * k)
            if colors: assert pg['cs'] == 19 and all(abs(a - b) <= 2 for a, b in zip(c, colors[i])), (c, colors[i])
            else: assert pg['cs'] == 18 and pg['bpp'] == 8
            # Orizzontale: ruotata in senso orario, l'angolo in alto a sinistra finisce in alto a destra.
            if name == 'orizzontale': assert x0 > pg['w'] / 2 and y0 < pg['h'] / 2
        return f'  ok  {name}: {count} facciate a {pages[0]["dpi"]} dpi'
    finally:
        p.terminate(); p.wait()

from concurrent.futures import ThreadPoolExecutor
try:
    subprocess.run(['cargo', 'build', '-q', '-p', 'inko-core', '--example', 'stampa'], cwd=root, check=True)
    with ThreadPoolExecutor(4) as ex:
        for l in ex.map(lambda t: run(*t), enumerate(cases)): print(l)
finally:
    shutil.rmtree(tmp, ignore_errors=True)
