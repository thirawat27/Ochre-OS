# Puts the scenes of drive5.py together: full size, 60 pictures a second.
import json, os, sys
from PIL import Image, ImageDraw, ImageFont

F = '../w-three/assets/fonts/NotoSans-Bold.ttf'
W, H, B = 1360, 768, 56
font = ImageFont.truetype(F, 26)
FPS = 60
# clip, from, longest rest, last rest, caption
C = [
    ('a/inst', 0, .7, 1.0, 'Installing: choose a disk, and the system copies itself'),
    ('b/boot', 'auto', .5, .4, 'Ochre OS starts'),
    ('b/setup', 0, .6, 1.0, 'The first start: language, name and look'),
    ('c/start', .1, .9, .1, 'Start: the everyday apps are there; type to find one'),
    ('c/calc', .1, .3, .9, 'Calculator'),
    ('c/files', .1, .6, 1.0, 'Files, with previews, and Photos'),
    ('e/note', .1, .5, .9, 'Notepad checks the spelling'),
    ('d/music', .1, .5, .3, 'Music'),
    ('d/video', .1, .4, .1, 'Video'),
    ('e/weather', .3, .8, .9, 'Weather'),
    ('f/disks', .3, .6, .9, 'Disks: space and health'),
    ('t/task', 0, 1.0, .5, 'Task Manager'),
    ('g/set', .1, .5, .7, 'Settings: light or dark, any accent color'),
    ('h/snap', 0, .3, .4, 'Drag a window to an edge and it takes half of the screen'),
    ('h/snap2', .1, .3, 1.0, 'Drag a window to an edge and it takes half of the screen'),
    ('l/sw', .1, .45, .2, 'Alt+Tab: all open windows'),
    ('l/sw2', 0, .3, .7, 'Alt+Tab: all open windows'),
    ('i/now', .8, .9, 1.2, 'Notifications, calendar and switches'),
    ('i/lock', .1, .3, 1.1, 'Lock screen'),
    ('j/info', 0, .3, 1.3, 'Terminal'),
    ('k/text', .1, .4, 1.8, 'Text mode: the system without a desktop'),
]
SAME = {'c/calc', 'h/snap2', 'l/sw2'}


def frame(p, cap):
    im = Image.new('RGB', (W, H + B), (30, 26, 33))
    im.paste(Image.open(p).convert('RGB'), (0, 0))
    ImageDraw.Draw(im).text((W // 2, H + B // 2 - 2), cap, font=font, fill=(255, 255, 255), anchor='mm')
    return im


def plan():
    """(clip, number of the picture, how many 60ths it stays) in order."""
    out = []
    for d, a, rest, last, cap in C:
        t = json.load(open(f'out/{d}/times.json'))
        n = len(t) - 1
        a = max(0, t[-1] - 3.2) if a == 'auto' else a
        k = [i for i in range(n) if t[i] >= a] or [n - 1]
        for j, i in enumerate(k):
            s = min(rest, t[k[j + 1]] - t[i]) if j + 1 < len(k) else last
            # Whole pictures: a small unevenness of the recording is not passed on.
            out.append((d, i, max(1, round(s * FPS)), cap))
    return out


if __name__ == '__main__':
    quality = int(sys.argv[1])
    out, p = sys.argv[2], plan()
    print(len(p), 'pictures', round(sum(x[2] for x in p) / FPS, 1), 's')

    def pictures():
        prev = None
        for d, i, n, cap in p:
            im = frame(f'out/{d}/{i:05}.png', cap)
            if prev is not None and d != prev[0] and d not in SAME:
                for j in range(1, 9):
                    yield Image.blend(prev[1], im, j / 9), 1
            yield im, n
            prev = (d, im)

    ims, ds, at = [], [], 0
    first = None
    lens = []

    def gen():
        for im, n in pictures():
            lens.append(n)
            yield im

    # The lengths are needed before the pictures are made.
    ln, prev = [], None
    for d, i, n, cap in p:
        if prev is not None and d != prev and d not in SAME:
            ln += [1] * 8
        ln.append(n)
        prev = d
    for n in ln:
        ds.append(round((at + n) * 1000 / FPS) - round(at * 1000 / FPS))
        at += n
    g = gen()
    first = next(g)
    first.save(out, save_all=True, append_images=g, duration=ds, loop=0, quality=quality, method=3, kmin=0, kmax=1)
    print(out, round(os.path.getsize(out) / 1e6, 2), 'MB')
