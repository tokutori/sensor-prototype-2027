"""Temporary, append-only USB capture. Only CSV export expands axes and formats time."""
import csv
import io
import struct
import tempfile
from datetime import datetime, timezone
from functools import lru_cache

# PC receipt in Unix microseconds, packet sequence, flags, then one S27 record.
ROW = struct.Struct("<QIBQIBBBx24s")
META = struct.Struct("<QIB")
HEADER = ("time_us,seq,channel,value,unit,status,raw,name,source,utc_us,"
          "pc_received_at,pc_received_unix_us,time_source,packet_seq,sd_recording\r\n")
AXES = ("ax", "ay", "az", "gx", "gy", "gz")


def imu(key, label):
    return [(f"{key}.{axis}", f"{label} {axis}", "LSB", 1) for axis in AXES]


SIGNALS = {
    1: [("tsd20", "TSD20 距離", "mm", 1)],
    2: [("mb1240", "MB1240 距離", "mm", 1)],
    3: [("dps310.pressure", "DPS310 気圧", "hPa", 10000),
        ("dps310.temp", "DPS310 温度", "°C", 100)],
    4: [("as5600", "AS5600 角度", "°", 4096)],
    5: imu("mpu6050", "MPU-6050"),
    6: imu("icm45688p", "ICM-45688-P"),
    7: [("sync", "SYNC", "µs", 1)],
}


@lru_cache(maxsize=256)
def local_iso(us):
    seconds, micros = divmod(us, 1_000_000)
    return (datetime.fromtimestamp(seconds, timezone.utc).replace(microsecond=micros)
            .astimezone().isoformat(timespec="microseconds"))


def csv_rows(data):
    out = io.StringIO(newline="")
    write = csv.writer(out).writerow
    for received, packet, flags, us, seq, sensor, status, clock, payload in ROW.iter_unpack(data):
        raw = struct.unpack("<q", payload[:8]) if sensor == 7 else struct.unpack("<6i", payload)
        utc = raw[0] if sensor == 7 and status == 0 and raw[0] else ""
        source = "MOCK" if flags & 1 else "実測"
        for index, (key, name, unit, divisor) in enumerate(SIGNALS[sensor]):
            v = raw[index]
            value = v if divisor == 1 else v * (360 if sensor == 4 else 1) / divisor
            if status not in (0, 1, 6) or (sensor == 7 and not utc):
                value = ""
            write((us, seq, key, value, unit, status, v, name, source, utc,
                   local_iso(received), received, clock, packet, (flags >> 1) & 1))
    return out.getvalue().encode("utf-8")


class Capture:
    def __init__(self):
        self.file = tempfile.TemporaryFile(mode="w+b")
        self.size = 0
        self.failed = False
        self.mock = False

    def append(self, frame, received):
        if self.failed:
            return
        self.mock |= bool(frame[4] & 1)
        prefix = META.pack(received, int.from_bytes(frame[6:10], "little"), frame[4])
        block = b"".join(prefix + frame[i:i+40] for i in range(12, len(frame), 40))
        try:
            if self.file.write(block) != len(block):
                raise OSError("short capture write")
            self.size += len(block)
        except OSError:
            self.failed = True

    def read(self, start, end):
        # Only the event loop touches the file. CSV conversion runs separately.
        try:
            self.file.seek(start)
            data = self.file.read(end - start)
            if len(data) != end - start:
                raise OSError("short capture read")
            return data
        finally:
            self.file.seek(self.size)

    def close(self):
        self.file.close()
