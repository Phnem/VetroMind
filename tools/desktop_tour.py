"""Walk through the desktop app in its own window, film it and save pictures. Windows only.

    python tools/desktop_tour.py out_dir [gradle arguments]

Needs numpy, Pillow and ffmpeg. The steps are in tools/desktop_tour.txt, the walk itself in DesktopTour.kt.
The window may be covered by others: Windows draws it for us, nothing else of the desktop gets into the film.
"""
import ctypes, os, re, shutil, socket, subprocess, sys, threading, time
from concurrent.futures import ThreadPoolExecutor
from ctypes import wintypes
from pathlib import Path
import numpy as np
from PIL import Image

FPS = 30
here = Path(__file__).resolve().parent
project = Path(os.environ.get("VETRO_TOUR_PROJECT", here.parent / "app-kmp"))
out = Path(sys.argv[1]).resolve(); out.mkdir(parents=True, exist_ok=True)
user, gdi = ctypes.WinDLL("user32"), ctypes.WinDLL("gdi32")
user.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
for f in (user.GetWindowDC, user.GetDC, gdi.CreateCompatibleDC, gdi.CreateDIBSection, gdi.SelectObject): f.restype = ctypes.c_void_p


class Camera:
    """The client area of one window, into memory."""

    def __init__(self, hwnd):
        self.hwnd, self.size = hwnd, None

    def frame(self):
        r = wintypes.RECT(); user.GetClientRect(self.hwnd, ctypes.byref(r))
        if r.right < 2 or r.bottom < 2: return None
        if self.size != (r.right, r.bottom):
            self.size = (r.right, r.bottom)
            head = (ctypes.c_uint32 * 10)(40, r.right, 2**32 - r.bottom, 1 | 32 << 16)
            bits = ctypes.c_void_p()
            self.dc = ctypes.c_void_p(gdi.CreateCompatibleDC(None))
            bitmap = ctypes.c_void_p(gdi.CreateDIBSection(self.dc, head, 0, ctypes.byref(bits), None, 0))
            gdi.SelectObject(self.dc, bitmap)
            self.pixels = np.ctypeslib.as_array(ctypes.cast(bits, ctypes.POINTER(ctypes.c_uint8)), (r.bottom, r.right, 4))
        user.PrintWindow(self.hwnd, self.dc, 3)  # client area, drawn by the GPU too
        return self.pixels.copy()


def find_window(pid):
    found = []
    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def look(hwnd, _):
        owner = wintypes.DWORD(); user.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        name = ctypes.create_unicode_buffer(64); user.GetWindowTextW(hwnd, name, 64)
        if owner.value == pid and name.value == "Vetro Mind" and user.IsWindowVisible(hwnd): found.append(hwnd)
        return True
    user.EnumWindows(look, 0)
    return found[0]


pointer = Image.new("RGBA", (104, 104))
from PIL import ImageDraw
ImageDraw.Draw(pointer).polygon([(4, 4), (4, 76), (21, 60), (33, 88), (46, 82), (34, 55), (58, 55)], fill="white", outline="black", width=5)
pointer = np.asarray(pointer.resize((26, 26), Image.LANCZOS)).astype(np.float32)


def draw_pointer(frame, x, y, down):
    if down:
        yy, xx = np.ogrid[:frame.shape[0], :frame.shape[1]]
        ring = (xx - x) ** 2 + (yy - y) ** 2 < 18 ** 2
        frame[ring, :3] = (frame[ring, :3] * .6 + np.array([101, 188, 235]) * .4).astype(np.uint8)
    h, w = min(26, frame.shape[0] - y), min(26, frame.shape[1] - x)
    if h <= 0 or w <= 0 or x < 0 or y < 0: return
    a = pointer[:h, :w, 3:] / 255
    frame[y:y + h, x:x + w, :3] = (frame[y:y + h, x:x + w, :3] * (1 - a) + pointer[:h, :w, 2::-1] * a).astype(np.uint8)


ear = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); ear.bind(("127.0.0.1", 0)); ear.settimeout(2)
steps = os.environ.get("VETRO_TOUR_STEPS", str(here / "desktop_tour.txt"))
env = dict(os.environ, VETRO_TOUR=str(ear.getsockname()[1]), VETRO_TOUR_STEPS=steps)
log = open(out / "tour.log", "wb")
run = subprocess.Popen([str(project / "gradlew.bat"), "--offline", ":composeApp:desktopTest", "--rerun", "--tests", "*DesktopTour", "-i", *sys.argv[2:]],
                       cwd=project, env=env, stdout=log, stderr=subprocess.STDOUT)
while True:
    try: said = ear.recv(2000).decode()
    except socket.timeout:
        if run.poll() is not None: sys.exit(f"The app did not start, see {out / 'tour.log'}")
        continue
    if said.startswith("window "): break
camera = Camera(find_window(int(said.split()[1])))
scale = user.GetDpiForWindow(camera.hwnd) / 96
state = {"at": (-99, -99, 0), "shots": [], "end": False}


def listen():
    ear.settimeout(1)
    while not state["end"]:
        try: said = ear.recv(2000).decode().split(" ")
        except socket.timeout:
            if run.poll() is not None: state["end"] = True
            continue
        if said[0] == "at": state["at"] = (int(int(said[1]) * scale), int(int(said[2]) * scale), int(said[3]))
        elif said[0] == "shot": state["shots"].append(said[1])
        elif said[0] == "end": state["end"] = True


def save(page, numbers):
    first = film / f"{numbers[0]:06d}.jpg"
    Image.fromarray(page[:, :, 2::-1]).save(first, quality=93, subsampling=0)
    for n in numbers[1:]: os.link(first, film / f"{n:06d}.jpg")


threading.Thread(target=listen, daemon=True).start()
first = camera.frame()
# The film keeps one size; a window of another size is centred in it.
W, H = first.shape[1] // 2 * 2, first.shape[0] // 2 * 2
film = out / "frames"; shutil.rmtree(film, ignore_errors=True); film.mkdir()
writers = ThreadPoolExecutor(6)
start, written, real = time.perf_counter(), 0, 0
while not state["end"]:
    frame = camera.frame()
    if frame is None: continue
    real += 1
    while state["shots"]:
        Image.fromarray(frame[:, :, 2::-1]).save(out / (state["shots"].pop(0) + ".png"))
    draw_pointer(frame, *state["at"])
    page = np.zeros((H, W, 4), np.uint8)
    h, w = min(H, frame.shape[0]), min(W, frame.shape[1])
    top, left = (H - h) // 2, (W - w) // 2
    page[top:top + h, left:left + w] = frame[:h, :w]
    due = int((time.perf_counter() - start) * FPS) + 1
    if due > written:
        # A picture that stayed longer than one frame is the same file under the next numbers.
        writers.submit(save, page, range(written, due)); written = due
    time.sleep(max(0, start + written / FPS - time.perf_counter()))
writers.shutdown()
subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-framerate", str(FPS), "-i", str(film / "%06d.jpg"),
                "-c:v", "h264_mf", "-b:v", "8M", "-pix_fmt", "nv12", str(out / "tour.mp4")], check=True)
shutil.rmtree(film)
print(f"{written / FPS:.0f} s, {real / (written / FPS):.0f} pictures a second")
code = run.wait()
text = (out / "tour.log").read_text("utf8", "ignore")
print("\n".join(re.findall(r"^\s*(?:TOUR no .*|.*Not found on the screen.*)$", text, re.M)[:20]))
sys.exit(code)
