"""Record what the pinned MIT reference controller sends for fixed jobs.

Run with:  python3 -I gen.py <package dir> <output dir>

`<package dir>` holds meerk40t/balormk/{controller,mock_connection,usb_connection}.py
from MeerK40t commit 76106c5bc54e4a33c9248e9916a0e3009b5bbf5d (MIT).
No USB library is needed: the connection is replaced with a recorder that
answers every read with "ready, not busy".

Output: one text file per job. Each line is `W <hex>` for a write (12 bytes
for a single command, 3072 bytes for a list packet) or `R <hex>` for the
8-byte reply the recorder returned.
"""
import struct
import sys
import types

pkg_dir, out_dir = sys.argv[1], sys.argv[2]
sys.path.insert(0, pkg_dir)

# The reference imports pyusb at module load. Nothing here touches USB, so
# empty stand-ins are enough.
usb = types.ModuleType("usb")
core = types.ModuleType("usb.core")
util = types.ModuleType("usb.util")
backend = types.ModuleType("usb.backend")
libusb1 = types.ModuleType("usb.backend.libusb1")


class NoBackendError(Exception):
    pass


class USBError(Exception):
    backend_error_code = None


core.NoBackendError = NoBackendError
core.USBError = USBError
core.find = lambda **kwargs: []
libusb1.LIBUSB_ERROR_ACCESS = -3
libusb1.LIBUSB_ERROR_NOT_FOUND = -5
usb.core, usb.util, usb.backend, backend.libusb1 = core, util, backend, libusb1
sys.modules.update(
    {
        "usb": usb,
        "usb.core": core,
        "usb.util": util,
        "usb.backend": backend,
        "usb.backend.libusb1": libusb1,
    }
)

from meerk40t.balormk import controller as ref  # noqa: E402

READY = struct.pack("<4H", 0, 0, 0, 0x20)


class Recorder:
    def __init__(self):
        self.log = []

    def is_open(self, index=0):
        return True

    def open(self, index=0):
        return index

    def close(self, index=0):
        pass

    def write(self, index=0, packet=None):
        assert len(packet) in (0xC, 0xC00)
        self.log.append("W " + bytes(packet).hex())

    def read(self, index=0):
        self.log.append("R " + READY.hex())
        return READY


class Channel:
    def __call__(self, *args, **kwargs):
        pass

    def watch(self, *args, **kwargs):
        pass

    def _(self, text):
        return text


class View:
    def __init__(self, galvos_per_mm):
        self.galvos_per_mm = galvos_per_mm

    def position(self, x, y, vector=False, margins=True):
        return self.galvos_per_mm, self.galvos_per_mm

    def iposition(self, x, y):
        return x, y


class Service:
    """The settings the reference controller reads, at the reference defaults."""

    safe_label = "golden"
    signal_updates = False
    corfile_enabled = False
    corfile = None
    first_pulse_killer = 200
    pwm_pulse_width = 125
    pwm_half_period = 125
    standby_param_1 = 2000
    standby_param_2 = 20
    timing_mode = 1
    delay_mode = 1
    laser_mode = 1
    control_mode = 0
    fpk2_p1 = 0xFFB
    fpk2_p2 = 1
    fpk2_p3 = 409
    fpk2_p4 = 100
    fly_res_p1 = 0
    fly_res_p2 = 99
    fly_res_p3 = 1000
    fly_res_p4 = 25
    serial_enable = False
    serial = None
    delay_openmo = 8.0
    default_rapid_speed = 2000.0
    default_power = 500.0
    default_speed = 100.0
    default_frequency = 30.0
    default_fpk = 10.0
    default_pulse_width = 4
    delay_laser_on = 100.0
    delay_laser_off = 100.0
    delay_polygon = 100.0
    delay_end = 300.0
    pulse_width_enabled = False
    power_invert = False

    def __init__(self, source, galvos_per_mm):
        self.source = source
        self.view = View(galvos_per_mm)

    def channel(self, *args, **kwargs):
        return Channel()

    def setting(self, kind, name, default):
        if not hasattr(self, name):
            setattr(self, name, default)
        return getattr(self, name)

    def signal(self, *args, **kwargs):
        pass

    def __call__(self, *args, **kwargs):
        pass


def controller(source="fiber", field_mm=100.0, **service_overrides):
    service = Service(source, 65534.0 / field_mm)
    for name, value in service_overrides.items():
        setattr(service, name, value)
    con = ref.GalvoController(service)
    con.connection = Recorder()
    return con


def save(name, con):
    with open(f"{out_dir}/{name}.txt", "w") as handle:
        handle.write("\n".join(con.connection.log) + "\n")
    print(name, len(con.connection.log), "lines")


def units_per_mm(field_mm=100.0):
    return 65534.0 / field_mm


LONG, SHORT, LONG_MM = 200, 8, 10.0


def jump(con, x, y, field_mm=100.0):
    con.goto(x, y, long=LONG, short=SHORT, distance_limit=LONG_MM * units_per_mm(field_mm))


def settings(power_percent, speed_mm_s, frequency_khz, pulse_width=None):
    values = {
        "power": power_percent * 10.0,
        "speed": speed_mm_s,
        "frequency": frequency_khz,
        "rapid_enabled": True,
        "rapid_speed": 2000.0,
        "timing_enabled": True,
        "delay_laser_on": 100.0,
        "delay_laser_off": 100.0,
        "delay_polygon": 100.0,
    }
    if pulse_width is not None:
        values["pulse_width_enabled"] = True
        values["pulse_width"] = pulse_width
    return values


def finish(con):
    con.list_delay_time(int(300.0 / 10.0))
    con.rapid_mode()


# --- init -----------------------------------------------------------------
con = controller()
con.init_laser()
save("init_fiber", con)

# --- marked rectangle (fiber) ----------------------------------------------
con = controller()
con.program_mode()
con.set_settings(settings(40.0, 1000.0, 30.0))
jump(con, 0x4000, 0x4000)
for x, y in [(0xC000, 0x4000), (0xC000, 0xC000), (0x4000, 0xC000), (0x4000, 0x4000)]:
    con.mark(x, y)
finish(con)
save("marked_rectangle_fiber", con)

# --- hatch fill (fiber, MOPA pulse width) ----------------------------------
con = controller(pulse_width_enabled=True)
con.program_mode()
con.set_settings(settings(30.0, 2000.0, 30.0, pulse_width=100))
for (x0, y0), (x1, y1) in [
    ((0x4000, 0x8000), (0x6667, 0x8000)),
    ((0x9999, 0x8000), (0xC000, 0x8000)),
    ((0xC000, 0x8148), (0x9999, 0x8148)),
    ((0x6667, 0x8148), (0x4000, 0x8148)),
    ((0x4000, 0x828F), (0xC000, 0x828F)),
]:
    jump(con, x0, y0)
    con.mark(x1, y1)
finish(con)
save("hatch_fill_mopa", con)

# --- parameter change mid-job (fiber) --------------------------------------
con = controller()
con.program_mode()
con.set_settings(settings(40.0, 1000.0, 30.0))
jump(con, 0x4000, 0x4000)
con.mark(0xC000, 0x4000)
con.set_settings(settings(80.0, 500.0, 60.0))
jump(con, 0x4000, 0x8000)
con.mark(0xC000, 0x8000)
finish(con)
save("two_parameter_sets_fiber", con)

# --- marked line (CO2 style PWM source) ------------------------------------
con = controller(source="co2")
con.program_mode()
con.set_settings(settings(40.0, 1000.0, 20.0))
jump(con, 0x4000, 0x4000)
con.mark(0xC000, 0x4000)
finish(con)
save("marked_line_co2", con)

# --- framed rectangle (pointer only) ---------------------------------------
con = controller()
con._light_speed = 2000.0
con._dark_speed = 2000.0
con._goto_speed = 2000.0
con.light_mode()
for x, y in [
    (0x4000, 0x4000),
    (0xC000, 0x4000),
    (0xC000, 0xC000),
    (0x4000, 0xC000),
    (0x4000, 0x4000),
]:
    con.light(x, y, long=LONG, short=SHORT, distance_limit=LONG_MM * units_per_mm())
if con.light_off():
    con.list_write_port()
con.rapid_mode()
save("framed_rectangle", con)

# --- a list longer than one packet -----------------------------------------
con = controller()
con.program_mode()
con.set_settings(settings(40.0, 1000.0, 30.0))
for row in range(400):
    y = 0x4000 + row * 16
    jump(con, 0x4000, y)
    con.mark(0xC000, y)
finish(con)
save("long_fill_fiber", con)

# --- stop -------------------------------------------------------------------
con = controller()
con.program_mode()
con.set_settings(settings(40.0, 1000.0, 30.0))
jump(con, 0x4000, 0x4000)
con.mark(0xC000, 0x4000)
con.abort()
save("abort_mid_list", con)

# --- pause and resume --------------------------------------------------------
con = controller()
con.mode = ref.DRIVER_STATE_PROGRAM
con.pause()
con.resume()
save("pause_resume", con)

# --- correction table --------------------------------------------------------
con = controller()
table = []
for j in range(65):
    for k in range(65):
        dx = (j * 65 + k) % 300 - 150
        dy = (k * 3 - j * 2)
        dx = dx if dx >= 0 else -dx + 0x8000
        dy = dy if dy >= 0 else -dy + 0x8000
        table.append([dx & 0xFFFF, dy & 0xFFFF])
con._write_correction_table(table)
# 4226 lines is a lot to keep in a repository. Keep the first and last lines
# and a digest of the whole transcript instead.
import hashlib

log = con.connection.log
digest = hashlib.sha256(("\n".join(log) + "\n").encode()).hexdigest()
with open(f"{out_dir}/correction_table.txt", "w") as handle:
    handle.write("\n".join(log[:4]) + "\n")
    handle.write("\n".join(log[-2:]) + "\n")
    handle.write(f"LINES {len(log)}\n")
    handle.write(f"SHA256 {digest}\n")
print("correction_table", len(log), "lines, digest", digest)
