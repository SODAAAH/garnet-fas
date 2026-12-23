import hashlib
import json
import os
import re
import struct
import shutil
import subprocess
import zipfile

ROOT = r"c:\Users\jahnm\Downloads\Compressed\Fast_Charging_v1\garnet-fas"
RELEASES = os.path.join(ROOT, "releases")

ELF_MAGIC = b"\x7fELF"
EM_AARCH64 = 183  # 0xB7
EM_BPF = 247      # 0xF7
EXPECTED_VERSION_CODE = 410


def parse_elf_machine(data: bytes) -> int:
    """Validate ELF magic and endianness (EI_DATA), then return e_machine."""
    if len(data) < 20:
        raise ValueError(f"ELF data too short ({len(data)} bytes; need >= 20)")
    if data[:4] != ELF_MAGIC:
        raise ValueError(f"Invalid ELF magic: {data[:4]!r}")
    ei_data = data[5]
    if ei_data == 1:
        endian = "<"
    elif ei_data == 2:
        endian = ">"
    else:
        raise ValueError(f"Invalid ELF EI_DATA byte order: {ei_data}")
    return struct.unpack_from(f"{endian}H", data, 18)[0]


def validate_elf_bytes(data: bytes, expected_machine: int, label: str) -> int:
    machine = parse_elf_machine(data)
    if machine != expected_machine:
        raise ValueError(
            f"{label}: unexpected ELF e_machine={machine} (0x{machine:X}); "
            f"expected {expected_machine} (0x{expected_machine:X})"
        )
    return machine


def read_module_metadata(prop_path: str) -> tuple[str, int]:
    if not os.path.exists(prop_path):
        raise FileNotFoundError(f"module.prop missing at {prop_path}")
    version = None
    version_code = None
    with open(prop_path, "r", encoding="utf-8") as f:
        for line in f:
            if line.startswith("version="):
                version = line.split("=", 1)[1].strip()
            elif line.startswith("versionCode="):
                raw = line.split("=", 1)[1].strip()
                version_code = int(raw)
    if not version or version_code is None:
        raise ValueError(f"module.prop missing version or versionCode: {prop_path}")
    return version, version_code


def read_manager_metadata(gradle_path: str) -> tuple[str, int]:
    if not os.path.exists(gradle_path):
        raise FileNotFoundError(f"build.gradle.kts missing at {gradle_path}")
    with open(gradle_path, "r", encoding="utf-8") as f:
        content = f.read()
    m_name = re.search(r'versionName\s*=\s*"([^"]+)"', content)
    m_code = re.search(r'versionCode\s*=\s*(\d+)', content)
    if not m_name or not m_code:
        raise ValueError(f"build.gradle.kts missing versionName or versionCode: {gradle_path}")
    return f"v{m_name.group(1)}", int(m_code.group(1))


def validate_release_versions(
    mod_ver: str,
    mod_vc: int,
    mgr_ver: str,
    mgr_vc: int,
    expected_vc: int = EXPECTED_VERSION_CODE,
) -> None:
    if mod_ver != mgr_ver:
        raise RuntimeError(f"Version mismatch: module={mod_ver} vs manager={mgr_ver}")
    if mod_vc != mgr_vc:
        raise RuntimeError(f"versionCode mismatch: module={mod_vc} vs manager={mgr_vc}")
    if mod_vc != expected_vc:
        raise RuntimeError(
            f"Unexpected versionCode={mod_vc}; expected {expected_vc} for release {mgr_ver}"
        )


def read_git_provenance(root: str) -> dict:
    """Read Git HEAD SHA and dirty flag without rejecting a dirty working tree."""
    try:
        head = subprocess.check_output(
            ["git", "-C", root, "rev-parse", "HEAD"],
            text=True,
            stderr=subprocess.DEVNULL,
        ).strip()
    except Exception:
        head = "unknown"
    try:
        status = subprocess.check_output(
            ["git", "-C", root, "status", "--porcelain"],
            text=True,
            stderr=subprocess.DEVNULL,
        )
        dirty = bool(status.strip())
    except Exception:
        dirty = None
    return {"git_head": head, "git_dirty": dirty}


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest().upper()


def add_zip_file(
    zf: zipfile.ZipFile,
    src_path: str,
    arcname: str,
    executable: bool = False,
    text_lf: bool = False,
) -> None:
    with open(src_path, "rb") as f:
        data = f.read()
    if text_lf:
        data = data.replace(b"\r\n", b"\n")
    zi = zipfile.ZipInfo(arcname)
    zi.create_system = 3  # Unix
    perm = 0o755 if executable else 0o644
    zi.external_attr = (0o100000 | perm) << 16
    zf.writestr(zi, data, compress_type=zipfile.ZIP_DEFLATED)


def build_release() -> None:
    os.makedirs(RELEASES, exist_ok=True)
    mod_ver, mod_vc = read_module_metadata(os.path.join(ROOT, "module", "module.prop"))
    mgr_ver, mgr_vc = read_manager_metadata(os.path.join(ROOT, "android", "app", "build.gradle.kts"))
    validate_release_versions(mod_ver, mod_vc, mgr_ver, mgr_vc)
    version_tag = mgr_ver

    # 1. Copy compiled release APK (fail loudly if missing)
    apk_src = os.path.join(
        ROOT, "android", "app", "build", "outputs", "apk", "release", "app-release.apk"
    )
    if not os.path.exists(apk_src):
        raise FileNotFoundError(
            f"Signed release APK missing at {apk_src}; run gradlew clean assembleRelease first."
        )

    # Validate mandatory native binaries & ELF architectures before packaging
    bin_src = os.path.join(ROOT, "engine", "target", "aarch64-linux-android", "release", "garnet-fasd")
    ebpf_src = os.path.join(ROOT, "ebpf", "frame_uprobe.o")
    if not os.path.exists(bin_src):
        raise FileNotFoundError(f"ARM64 binary missing: {bin_src}")
    if not os.path.exists(ebpf_src):
        raise FileNotFoundError(f"Compiled eBPF object missing: {ebpf_src}")
    with open(bin_src, "rb") as bf:
        bin_machine = validate_elf_bytes(bf.read(64), EM_AARCH64, "bin/garnet-fasd")
    with open(ebpf_src, "rb") as ef:
        ebpf_machine = validate_elf_bytes(ef.read(64), EM_BPF, "ebpf/frame_uprobe.o")

    apk_dst = os.path.join(RELEASES, f"GarnetFAS-Manager-{version_tag}.apk")
    shutil.copy2(apk_src, apk_dst)
    print("Packaged APK:", apk_dst, os.path.getsize(apk_dst), "bytes")

    # 2. Build KernelSU Next module ZIP
    ksu_zip = os.path.join(RELEASES, f"GarnetFAS-KernelSU-{version_tag}.zip")
    with zipfile.ZipFile(ksu_zip, "w") as zf:
        mod_dir = os.path.join(ROOT, "module")
        for fn in [
            "module.prop",
            "post-fs-data.sh",
            "service.sh",
            "customize.sh",
            "uninstall.sh",
            "action.sh",
        ]:
            add_zip_file(zf, os.path.join(mod_dir, fn), fn, executable=fn.endswith(".sh"), text_lf=True)

        for cfg in ["garnet-fas.toml", "games.toml"]:
            add_zip_file(zf, os.path.join(ROOT, "config", cfg), f"config/{cfg}", executable=False, text_lf=True)

        add_zip_file(zf, bin_src, "bin/garnet-fasd", executable=True, text_lf=False)
        add_zip_file(zf, ebpf_src, "ebpf/frame_uprobe.o", executable=False, text_lf=False)
        add_zip_file(zf, apk_src, "apk/GarnetFASManager.apk", executable=False, text_lf=False)

        updater_bin = "#!/sbin/sh\nOUTFD=$2\nZIPFILE=$3\n# Handled natively by KernelSU Next\nexit 0\n"
        zi = zipfile.ZipInfo("META-INF/com/google/android/update-binary")
        zi.create_system = 3
        zi.external_attr = 0o100755 << 16
        zf.writestr(zi, updater_bin.encode("utf-8"), compress_type=zipfile.ZIP_DEFLATED)

        zi2 = zipfile.ZipInfo("META-INF/com/google/android/updater-script")
        zi2.create_system = 3
        zi2.external_attr = 0o100644 << 16
        zf.writestr(zi2, b"#MAGISK\n", compress_type=zipfile.ZIP_DEFLATED)

    print(
        f"Engine version: {mod_ver} (vc={mod_vc}) | Manager version: {mgr_ver} (vc={mgr_vc}) | "
        f"ELF machines: bin=0x{bin_machine:X}, ebpf=0x{ebpf_machine:X}"
    )
    print("Packaged KernelSU ZIP:", ksu_zip, os.path.getsize(ksu_zip), "bytes")

    # 3. Build Source ZIP
    src_zip = os.path.join(RELEASES, "GarnetFAS-Source.zip")
    exclude_dirs = {
        "target", "build", ".gradle", ".git", "releases", ".venv",
        "__pycache__", "dist", ".pytest_cache", ".agents",
    }
    exclude_exts = {".zip", ".apk", ".pftrace", ".patch"}
    exclude_files = {"local.properties"}
    with zipfile.ZipFile(src_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for cur_root, dirs, files in os.walk(ROOT):
            dirs[:] = [d for d in dirs if d not in exclude_dirs]
            for file in files:
                ext = os.path.splitext(file)[1].lower()
                if ext in exclude_exts or file in exclude_files or file.startswith("AZenith-"):
                    continue
                full = os.path.join(cur_root, file)
                rel = os.path.relpath(full, ROOT).replace("\\", "/")
                zf.write(full, f"garnet-fas/{rel}")

    print("Packaged Source ZIP:", src_zip, os.path.getsize(src_zip), "bytes")

    # 4. Write release manifest (with Git provenance) & SHA-256 checksums
    artifacts = [apk_dst, ksu_zip, src_zip]
    checksums = {os.path.basename(p): sha256_file(p) for p in artifacts}
    git_info = read_git_provenance(ROOT)
    manifest = {
        "version": version_tag,
        "version_code": mgr_vc,
        "engine_version": mod_ver,
        "engine_version_code": mod_vc,
        "manager_version": mgr_ver,
        "manager_version_code": mgr_vc,
        "target_device": "garnet",
        "android_target": 16,
        "abi": "arm64-v8a",
        "standalone": True,
        "optional_dplus_default": False,
        "elf_machines": {
            "bin/garnet-fasd": f"0x{bin_machine:X}",
            "ebpf/frame_uprobe.o": f"0x{ebpf_machine:X}",
        },
        **git_info,
        "sha256": checksums,
        "engine_binary_sha256": sha256_file(bin_src),
        "ebpf_object_sha256": sha256_file(ebpf_src),
    }
    manifest_path = os.path.join(RELEASES, f"manifest-{version_tag}.json")
    with open(manifest_path, "w", encoding="utf-8") as mf:
        json.dump(manifest, mf, indent=2)
        mf.write("\n")
    sums_path = os.path.join(RELEASES, f"SHA256SUMS-{version_tag}.txt")
    with open(sums_path, "w", encoding="utf-8") as sf:
        for name, digest in checksums.items():
            sf.write(f"{digest}  {name}\n")
        sf.write(f"{sha256_file(bin_src)}  bin/garnet-fasd\n")
        sf.write(f"{sha256_file(ebpf_src)}  ebpf/frame_uprobe.o\n")
    print("Wrote manifest:", manifest_path)
    print("Wrote checksums:", sums_path)


if __name__ == "__main__":
    build_release()
