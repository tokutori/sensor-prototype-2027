# uv run --with aiohttp --with pyserial python tests/usb_live_test.py
import asyncio
import csv
import io
import subprocess
from datetime import datetime
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from usb_live import Bridge, Decoder
from capture_csv import Capture, ROW, csv_rows


class Framing(unittest.TestCase):
    def test_export_keeps_hidden_history_and_receiver_time(self):
        bridge = Bridge(None)
        capture = Capture()
        self.addCleanup(capture.close)
        slow = asyncio.Queue(maxsize=1)
        bridge.clients[slow] = capture
        data = subprocess.check_output(["cargo", "run", "--locked", "--quiet",
                                        "--example", "live_sample"])
        start = 1_798_191_248_869_657
        packets = list(Decoder().feed(data))
        for i, packet in enumerate(packets):
            bridge.publish(packet, start + i * 10_000)
        end = capture.size
        self.assertEqual(slow.qsize(), 1)
        self.assertEqual(end, ROW.size * 16095)
        # Appending during a download must not change its snapshot or overwrite old data.
        block = capture.read(0, 30 * ROW.size)
        bridge.publish(packets[0], start + 6000000)
        self.assertEqual(capture.read(end, capture.size)[:8], (start+6000000).to_bytes(8, "little"))
        self.assertEqual(capture.read(0, len(block)), block)
        rows = list(csv.reader(io.StringIO(csv_rows(capture.read(0, end)).decode("utf-8"))))
        self.assertEqual(len(rows), 66135)
        self.assertEqual(len({r[2] for r in rows}), 18)
        self.assertEqual(int(rows[0][11]), start)
        self.assertEqual(round(datetime.fromisoformat(rows[0][10]).timestamp()*1e6), start)
        self.assertEqual(int(rows[-1][11]), start + (len(packets)-1)*10000)
        self.assertTrue(any(r[2]=="tsd20" and r[5]=="2" and r[3]=="" for r in rows))

    def test_fragmentation_corruption_and_restart(self):
        data = subprocess.check_output(["cargo", "run", "--locked", "--quiet",
                                        "--example", "live_sample"])
        decoder = Decoder()
        chunks = []
        for i in range(0, len(data), 127):
            chunks.extend(decoder.feed(data[i:i+127]))
        self.assertEqual(b"".join(chunks), data)
        self.assertEqual(sum(frame[5] for frame in chunks), 16095)
        self.assertEqual(decoder.errors, 0)
        broken = bytearray(chunks[0])
        broken[15] ^= 8
        frames = list(decoder.feed(b"boot\n" + broken + chunks[1] +
                                   chunks[2][:-1] + b"[sd] log\n" + chunks[3]))
        self.assertEqual(frames, [chunks[1], chunks[3]])
        self.assertEqual(decoder.errors, 2)
        list(decoder.feed(b"[stop] SD cl"))
        list(decoder.feed(b"osed. Press R to restart.\n"))
        self.assertEqual(decoder.stop, "計測停止・SD 保存完了")
        self.assertEqual(list(decoder.feed(chunks[0])), [chunks[0]])
        self.assertIsNone(decoder.stop)


if __name__ == "__main__":
    unittest.main()
