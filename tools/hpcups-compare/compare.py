"""Compares two PCL3 GUI jobs after their PJL headers; on a mismatch, says where."""

import re
import sys

ENTER = b"@PJL ENTER LANGUAGE=PCL3GUI\n"


def body(path):
    data = open(path, "rb").read()
    if not data.startswith(b"\x1bE\x1b%-12345X@PJL"):
        sys.exit(f"{path}: does not start with reset, UEL and PJL")
    at = data.find(ENTER)
    if at < 0:
        sys.exit(f"{path}: no {ENTER!r}")
    return data[at + len(ENTER):]


def main():
    ours_path, ref_path, label = sys.argv[1:4]
    ours, ref = body(ours_path), body(ref_path)
    rows = ref.count(b"\x1b*b")
    if ours == ref:
        print(f"OK    {label}: {len(ref)} bytes, {rows} raster commands identical")
        return 0
    n = min(len(ours), len(ref))
    i = next((k for k in range(n) if ours[k] != ref[k]), n)
    row = len(re.findall(rb"\x1b\*b\d+W", ref[:i]))
    print(f"FAIL  {label}: first difference at byte {i} of the body, in raster row {row}")
    print(f"      ours   ({len(ours)} bytes): {ours[max(0, i - 24):i + 24]!r}")
    print(f"      hpcups ({len(ref)} bytes): {ref[max(0, i - 24):i + 24]!r}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
