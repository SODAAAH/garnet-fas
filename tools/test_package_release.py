import os
import struct
import sys
import unittest

sys.path.insert(0, os.path.dirname(__file__))
import package_release as pr


def make_elf_header(ei_data: int, e_machine: int, magic: bytes = b"\x7fELF") -> bytes:
    endian = "<" if ei_data == 1 else ">"
    hdr = bytearray(64)
    hdr[0:4] = magic
    hdr[4] = 2  # ELFCLASS64
    hdr[5] = ei_data
    struct.pack_into(f"{endian}H", hdr, 18, e_machine)
    return bytes(hdr)


class TestPackageReleaseValidation(unittest.TestCase):
    def test_valid_elf_le_and_be(self):
        self.assertEqual(
            pr.validate_elf_bytes(make_elf_header(1, pr.EM_AARCH64), pr.EM_AARCH64, "bin"),
            pr.EM_AARCH64,
        )
        self.assertEqual(
            pr.validate_elf_bytes(make_elf_header(1, pr.EM_BPF), pr.EM_BPF, "ebpf"),
            pr.EM_BPF,
        )
        self.assertEqual(
            pr.validate_elf_bytes(make_elf_header(2, pr.EM_AARCH64), pr.EM_AARCH64, "be-bin"),
            pr.EM_AARCH64,
        )

    def test_invalid_elf_rejected(self):
        with self.assertRaises(ValueError):
            pr.parse_elf_machine(b"short")
        with self.assertRaises(ValueError):
            pr.parse_elf_machine(make_elf_header(1, pr.EM_AARCH64, magic=b"NOPE"))
        with self.assertRaises(ValueError):
            pr.parse_elf_machine(make_elf_header(0, pr.EM_AARCH64))
        with self.assertRaises(ValueError):
            pr.validate_elf_bytes(make_elf_header(1, 62), pr.EM_AARCH64, "wrong-arch")
        with self.assertRaises(ValueError):
            pr.validate_elf_bytes(make_elf_header(1, pr.EM_AARCH64), pr.EM_BPF, "not-bpf")

    def test_version_validation(self):
        pr.validate_release_versions("v4.1.0", 410, "v4.1.0", 410)
        with self.assertRaises(RuntimeError):
            pr.validate_release_versions("v3.2.3", 410, "v4.1.0", 410)
        with self.assertRaises(RuntimeError):
            pr.validate_release_versions("v4.1.0", 400, "v4.1.0", 410)
        with self.assertRaises(RuntimeError):
            pr.validate_release_versions("v4.1.0", 411, "v4.1.0", 411)

    def test_git_provenance_allows_dirty(self):
        prov = pr.read_git_provenance(pr.ROOT)
        self.assertIn("git_head", prov)
        self.assertIn("git_dirty", prov)
        self.assertTrue(len(prov["git_head"]) >= 7)


if __name__ == "__main__":
    unittest.main()
