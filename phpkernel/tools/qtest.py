#!/usr/bin/env python3
"""Boot the ISO in QEMU (headless, BIOS), drive the serial console.

usage: qtest.py [--iso ISO] [--timeout S] [--mem M] [--wait REGEX]
                [--screenshot FILE] [--display] CMD...

Waits for a shell prompt, then sends each CMD followed by a newline,
waiting for the prompt after each one. Everything read from the serial
port is echoed to stdout. A command "@mon <cmd>" goes to the QEMU
monitor instead (sendkey, mouse_move ...) and "@sleep <s>" just waits.
--screenshot saves the framebuffer at the end
(PPM via the QEMU monitor). Exits with QEMU killed (only the QEMU this
script started).
"""
import argparse
import os
import re
import select
import socket
import subprocess
import sys
import tempfile
import time

ap = argparse.ArgumentParser()
ap.add_argument("--iso", default=os.path.join(os.path.dirname(__file__), "..", "build", "phpkernel.iso"))
ap.add_argument("--timeout", type=float, default=60)
ap.add_argument("--boot-timeout", type=float, default=60)
ap.add_argument("--mem", default="2G")
ap.add_argument("--prompt", default=r"[#$] $")
ap.add_argument("--screenshot")
ap.add_argument("--display", action="store_true")
ap.add_argument("--extra", default="")
ap.add_argument("--sleep", type=float, default=0, help="seconds to wait after the last command")
ap.add_argument("cmds", nargs="*")
a = ap.parse_args()

tmp = tempfile.mkdtemp(prefix="qtest")
ser = os.path.join(tmp, "ser")
mon = os.path.join(tmp, "mon")
args = ["qemu-system-x86_64", "-M", "q35", "-m", a.mem, "-accel", "kvm", "-accel", "tcg",
        "-cpu", "max", "-no-reboot",
        "-chardev", f"socket,id=s0,path={ser},server=on,wait=off", "-serial", "chardev:s0",
        "-monitor", f"unix:{mon},server,nowait",
        "-cdrom", a.iso]
if not a.display:
    args += ["-display", "none"]
args += a.extra.split()
q = subprocess.Popen(args)
for _ in range(100):
    if os.path.exists(ser) and os.path.exists(mon):
        break
    time.sleep(0.05)
s = socket.socket(socket.AF_UNIX)
s.connect(ser)
s.setblocking(False)
buf = b""
prompt = re.compile(a.prompt.encode(), re.M)


def pump(t):
    global buf
    r, _, _ = select.select([s], [], [], t)
    if r:
        d = s.recv(65536)
        if not d:
            raise EOFError
        sys.stdout.write(d.decode("utf-8", "replace"))
        sys.stdout.flush()
        buf += d
        return True
    return False


def wait_for(rx, timeout):
    global buf
    end = time.time() + timeout
    while time.time() < end:
        m = rx.search(buf)
        if m:
            buf = buf[m.end():]
            return True
        if q.poll() is not None:
            return False
        try:
            pump(0.2)
        except EOFError:
            return False
    return False


def monitor(cmd):
    m = socket.socket(socket.AF_UNIX)
    m.connect(mon)
    m.settimeout(2)
    time.sleep(0.2)
    try:
        m.recv(4096)
    except Exception:
        pass
    m.sendall(cmd.encode() + b"\n")
    time.sleep(1)
    m.close()


rc = 0
try:
    if not wait_for(prompt, a.boot_timeout):
        print("\n[qtest] no prompt after boot", file=sys.stderr)
        rc = 1
    else:
        for c in a.cmds:
            if c.startswith("@mon "):        # QEMU monitor: sendkey, mouse_move...
                monitor(c[5:])
                continue
            if c.startswith("@sleep "):
                end = time.time() + float(c[7:])
                while time.time() < end:
                    try:
                        pump(0.2)
                    except EOFError:
                        break
                continue
            s.sendall(c.encode() + b"\n")
            if not wait_for(prompt, a.timeout):
                print(f"\n[qtest] timeout on: {c}", file=sys.stderr)
                rc = 1
                break
    end = time.time() + a.sleep
    while time.time() < end:
        try:
            pump(0.2)
        except EOFError:
            break
    if a.screenshot:
        monitor(f"screendump {os.path.abspath(a.screenshot)}")
finally:
    try:
        monitor("quit")
    except Exception:
        pass
    try:
        q.wait(5)
    except subprocess.TimeoutExpired:
        q.kill()
print()
sys.exit(rc)
