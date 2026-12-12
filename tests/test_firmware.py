"""Run with the handoff firmware tools and Unicorn on PYTHONPATH, passing the patched ELF."""
import struct
import sys

from test_storage import Firmware
from unicorn.arm_const import UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R3, UC_ARM_REG_SP

fw = Firmware(sys.argv[1])
rows = []
tuned = []


def hook(prefix, handler):
    name = next(k for k in fw.symbols if k.split(".")[0] == prefix)
    fw.hooks[fw.address(name) & ~1] = handler


def transmit():
    rows.append(fw.read(fw.cpu.reg_read(UC_ARM_REG_R0), fw.cpu.reg_read(UC_ARM_REG_R1)).decode())
    return 0


def sample():
    tuned.append(fw.cpu.reg_read(UC_ARM_REG_R0))
    fw.cpu.mem_write(fw.cpu.reg_read(UC_ARM_REG_R3), struct.pack("<II", 0x3f800001, 0x80000000))
    through, = struct.unpack("<I", fw.read(fw.cpu.reg_read(UC_ARM_REG_SP), 4))
    fw.cpu.mem_write(through, struct.pack("<II", 0x3e9abcde, 0xbebfffff))
    return 0


hook("CDC_Transmit_FS", transmit)
hook("acquire_point", sample)
for name in ["osRecursiveMutexWait", "osRecursiveMutexRelease", "set_frequency"]:
    hook(name, lambda: 0)

# Borrow the display transfer buffer while the emulated renderer is idle.
base = fw.address("lcd_buffer")
fw.cpu.mem_write(base, b"50000\x0050011\x004\x00")
fw.cpu.mem_write(base + 32, struct.pack("<III", base, base + 6, base + 12))
fw.call("cmd_hostscan", 0, 0, base + 32)
fw.call("cmd_hostscan", 0, 3, base + 32)
assert rows == ["hostscan 1\r\n"] + [
    f"{hz} 3f800001 80000000 3e9abcde bebfffff\r\n"
    for hz in [50000, 50003, 50007, 50011]
], rows
print("ARM hostscan capability probe, grid and exact IEEE-754 output passed")

rows.clear()
tuned.clear()
fw.cpu.mem_write(base, b"point\0")
fw.call("cmd_hostscan", 0, 1, base + 32)
for hz in (7140000, 50000, 1000000000):
    fw.cpu.mem_write(base, str(hz).encode() + b"\0")
    fw.call("cmd_hostscan", 0, 1, base + 32)
assert tuned == [7140000, 50000, 1000000000], tuned
assert rows == ["point 1\r\n"] + [
    f"{hz} 3f800001 80000000 3e9abcde bebfffff\r\n" for hz in tuned
], rows
print("ARM independent single-frequency reads passed")
