"""Run inside xvfb-run with -noreset. Uses synthetic pixels and input only."""
import contextlib
import ctypes
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

from PIL import Image

binary = os.environ["UU_TEST_BINARY"]
role = "UU_TEST_ROLE"


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


@contextlib.contextmanager
def process(*args, **kwargs):
    p = subprocess.Popen(args, start_new_session=True, **kwargs)
    try:
        yield p
    finally:
        if p.poll() is None:
            os.killpg(p.pid, signal.SIGTERM)
        p.wait(timeout=5)


def bridge(which, socket):
    return process(binary, "--exact", "tests::bridge_process", "--ignored",
                   env={**os.environ, role: which, "UU_TEST_SOCKET": str(socket)})


def wait(check):
    for _ in range(100):
        if check():
            return
        time.sleep(0.1)
    raise RuntimeError("test condition timed out")


def verify_input(events):
    x = ctypes.CDLL("libX11.so.6")
    xt = ctypes.CDLL("libXtst.so.6")
    x.XOpenDisplay.restype = ctypes.c_void_p
    display = ctypes.c_void_p(x.XOpenDisplay(None))
    assert display
    xt.XTestFakeMotionEvent(display, 0, 400, 300, 0)
    for down in (1, 0):
        xt.XTestFakeButtonEvent(display, 1, down, 0)
    for down in (1, 0):
        xt.XTestFakeKeyEvent(display, 38, down, 0)
    x.XSync(display, 0)
    x.XCloseDisplay(display)
    wait(lambda: "KeyPress event" in events.read_text()
         and "ButtonPress event" in events.read_text())


def sink(directory):
    socket = directory / "display.sock"
    with bridge("viewer", socket) as viewer:
        frame = directory / "synthetic.png"

        def pixels():
            assert viewer.poll() is None
            frame.unlink(missing_ok=True)
            run("/usr/bin/uuremote-server", "desktop-probe", str(frame),
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            with Image.open(frame) as image:
                assert image.size == (800, 600)
                points = [(10, 10), (789, 10), (10, 589), (789, 589)]
                return all(abs(a - b) <= 6 for point in points
                           for a, b in zip(image.getpixel(point), (51, 170, 85)))

        wait(pixels)
        verify_input(directory / "events")
        run("/usr/bin/uuremote-server", "desktop-video-probe", directory / "capture.h264",
            env={**os.environ, "UU_VIDEO_ENCODER": "cpu"}, timeout=30)
        assert (directory / "capture.h264").stat().st_size > 0


def handoff(directory):
    # The same UU capture process and H.264 file span all three states.
    selected = directory / "selected"
    selected.symlink_to(directory / "display.sock")
    env = {**os.environ, "UU_TEST_DIR": str(directory)}
    with process(binary, "--exact", "tests::handoff_stream", "--ignored", env=env) as stream:
        def has_color(expected):
            frame = directory / "sample.png"
            frame.unlink(missing_ok=True)
            run("/usr/bin/uuremote-server", "desktop-probe", str(frame),
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            with Image.open(frame) as image:
                return all(abs(a-b) < 8 for a,b in zip(image.getpixel((50, 50)), expected))

        wait(lambda: has_color((51, 170, 85)))
        time.sleep(0.5)
        selected.unlink()
        wait(lambda: has_color((0, 0, 0)))
        time.sleep(0.7)
        selected.symlink_to(directory / "desktop.sock")
        wait(lambda: has_color((42, 76, 196)))
        verify_input(directory / "desktop-events")
        assert stream.wait(timeout=35) == 0

    rgb = subprocess.check_output(["ffmpeg", "-loglevel", "error", "-i", str(directory / "handoff.h264"),
                                   "-vf", "crop=2:2:50:50,scale=1:1", "-pix_fmt", "rgb24",
                                   "-f", "rawvideo", "-"])
    samples = iter(zip(rgb[::3], rgb[1::3], rgb[2::3]))
    for expected in [(51, 170, 85), (0, 0, 0), (42, 76, 196)]:
        assert any(all(abs(a-b) < 12 for a,b in zip(color, expected)) for color in samples)
    print("One UU H.264 stream decoded across greeter, display gap and desktop.")


def source(directory):
    run("xsetroot", "-solid", "#33aa55")
    socket = directory / "display.sock"
    with (directory / "events").open("w") as events, process("stdbuf", "-oL", "xev",
            "-root", "-event", "keyboard", "-event", "button", stdout=events), bridge("source", socket) as server:
        wait(socket.is_socket)
        assert socket.stat().st_mode & 0o777 == 0o660
        listeners = subprocess.check_output(["ss", "-H", "-lntp"], text=True)
        assert f"pid={server.pid}," not in listeners
        with process("xvfb-run", "-a", "-s", "-screen 0 800x600x24 -noreset",
                     sys.executable, __file__, "desktop", directory):
            wait((directory / "desktop.sock").is_socket)
            run("xvfb-run", "-a", "-s", "-screen 0 800x600x24 -noreset", sys.executable,
                __file__, "sink", directory, timeout=75)


if sys.argv[1:] and sys.argv[1] == "sink":
    sink(Path(sys.argv[2]))
    handoff(Path(sys.argv[2]))
elif sys.argv[1:] and sys.argv[1] == "desktop":
    run("xsetroot", "-solid", "#2a4cc4")
    directory = Path(sys.argv[2])
    with (directory / "desktop-events").open("w") as events:
        child = subprocess.Popen(["stdbuf", "-oL", "xev", "-root", "-event", "keyboard",
                                  "-event", "button"], stdout=events)
        try:
            run(binary, "--exact", "tests::bridge_process", "--ignored",
                env={**os.environ, role: "source", "UU_TEST_SOCKET": str(directory / "desktop.sock")})
        finally:
            child.terminate()
            child.wait()
else:
    if not os.environ.get("UU_TEST_PRIVATE_X11"):
        raise SystemExit("use the isolated test command in README.md")
    with tempfile.TemporaryDirectory() as tmp:
        source(Path(tmp))
    print("Bridge passed: socket permissions, TCP isolation, captured pixels, click, key, video encoder.")
