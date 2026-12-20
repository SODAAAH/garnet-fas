import hashlib
import os
import re
import shutil
import zipfile

ROOT = r"c:\Users\jahnm\Downloads\Compressed\Fast_Charging_v1\garnet-fas"
RELEASES = os.path.join(ROOT, "releases")
os.makedirs(RELEASES, exist_ok=True)

def read_module_version() -> str:
    prop_path = os.path.join(ROOT, "module", "module.prop")
    if os.path.exists(prop_path):
        with open(prop_path, "r", encoding="utf-8") as f:
            for line in f:
                if line.startswith("version="):
                    return line.split("=", 1)[1].strip()
    return "v3.2.0"

def read_manager_version() -> str:
    gradle_path = os.path.join(ROOT, "android", "app", "build.gradle.kts")
    if os.path.exists(gradle_path):
        with open(gradle_path, "r", encoding="utf-8") as f:
            content = f.read()
        m = re.search(r'versionName\s*=\s*"([^"]+)"', content)
        if m:
            return f"v{m.group(1)}"
    return read_module_version()

def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest().upper()

ENGINE_VERSION_TAG = read_module_version()
MANAGER_VERSION_TAG = read_manager_version()
VERSION_TAG = MANAGER_VERSION_TAG

# 1. Copy compiled release APK (fail loudly if missing — never downgrade to unsigned/debug)
apk_src = os.path.join(ROOT, "android", "app", "build", "outputs", "apk", "release", "app-release.apk")
if not os.path.exists(apk_src):
    raise FileNotFoundError(
        f"Signed release APK missing at {apk_src}; run gradlew clean assembleRelease first."
    )

apk_dst = os.path.join(RELEASES, f"GarnetFAS-Manager-{VERSION_TAG}.apk")
shutil.copy2(apk_src, apk_dst)
print("Packaged APK:", apk_dst, os.path.getsize(apk_dst), "bytes")

# 2. Build KernelSU Next module ZIP (with LF line endings and executable permissions on scripts/binaries)
ksu_zip = os.path.join(RELEASES, f"GarnetFAS-KernelSU-{VERSION_TAG}.zip")
bin_src = os.path.join(ROOT, "engine", "target", "aarch64-linux-android", "release", "garnet-fasd")
ebpf_src = os.path.join(ROOT, "ebpf", "frame_uprobe.o")

def add_zip_file(zf: zipfile.ZipFile, src_path: str, arcname: str, executable: bool = False, text_lf: bool = False):
    with open(src_path, "rb") as f:
        data = f.read()
    if text_lf:
        data = data.replace(b"\r\n", b"\n")
    zi = zipfile.ZipInfo(arcname)
    zi.create_system = 3  # Unix
    perm = 0o755 if executable else 0o644
    zi.external_attr = (0o100000 | perm) << 16
    zf.writestr(zi, data, compress_type=zipfile.ZIP_DEFLATED)

with zipfile.ZipFile(ksu_zip, "w") as zf:
    mod_dir = os.path.join(ROOT, "module")
    for fn in ["module.prop", "post-fs-data.sh", "service.sh", "customize.sh", "uninstall.sh", "action.sh"]:
        is_sh = fn.endswith(".sh")
        add_zip_file(zf, os.path.join(mod_dir, fn), fn, executable=is_sh, text_lf=True)

    # Default configs
    for cfg in ["garnet-fas.toml", "games.toml"]:
        add_zip_file(zf, os.path.join(ROOT, "config", cfg), f"config/{cfg}", executable=False, text_lf=True)

    # ARM64 Rust daemon binary
    if os.path.exists(bin_src):
        add_zip_file(zf, bin_src, "bin/garnet-fasd", executable=True, text_lf=False)
    else:
        print("WARNING: ARM64 binary missing:", bin_src)

    # Compiled eBPF object
    if os.path.exists(ebpf_src):
        add_zip_file(zf, ebpf_src, "ebpf/frame_uprobe.o", executable=False, text_lf=False)

    # Embedded Garnet FAS Manager APK (regular data-app install via pm install -r; never placed in system/)
    if os.path.exists(apk_src):
        add_zip_file(zf, apk_src, "apk/GarnetFASManager.apk", executable=False, text_lf=False)
    else:
        raise FileNotFoundError(f"Release APK missing for KernelSU ZIP bundling: {apk_src}")

    # KernelSU META-INF updater-script standard wrapper
    updater_bin = "#!/sbin/sh\nOUTFD=$2\nZIPFILE=$3\n# Handled natively by KernelSU Next\nexit 0\n"
    zi = zipfile.ZipInfo("META-INF/com/google/android/update-binary")
    zi.create_system = 3
    zi.external_attr = (0o100755) << 16
    zf.writestr(zi, updater_bin.encode("utf-8"), compress_type=zipfile.ZIP_DEFLATED)

    zi2 = zipfile.ZipInfo("META-INF/com/google/android/updater-script")
    zi2.create_system = 3
    zi2.external_attr = (0o100644) << 16
    zf.writestr(zi2, b"#MAGISK\n", compress_type=zipfile.ZIP_DEFLATED)

print(f"Engine version: {ENGINE_VERSION_TAG} | Manager version: {MANAGER_VERSION_TAG}")
print("Packaged KernelSU ZIP:", ksu_zip, os.path.getsize(ksu_zip), "bytes")
if os.path.exists(bin_src):
    print("Engine binary SHA-256 (source):", sha256_file(bin_src))
    with zipfile.ZipFile(ksu_zip, "r") as zcheck:
        zipped_bin = zcheck.read("bin/garnet-fasd")
        print("Engine binary SHA-256 (zipped):", hashlib.sha256(zipped_bin).hexdigest().upper())

# 3. Build Source ZIP (excluding build/target/.gradle caches, .agents/, AZenith-*, local.properties, and *.pftrace)
src_zip = os.path.join(RELEASES, "GarnetFAS-Source.zip")
EXCLUDE_DIRS = {"target", "build", ".gradle", ".git", "releases", ".venv", "__pycache__", "dist", ".pytest_cache", ".agents"}
EXCLUDE_EXTS = {".zip", ".apk", ".pftrace"}
EXCLUDE_FILES = {"local.properties"}
with zipfile.ZipFile(src_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
    for cur_root, dirs, files in os.walk(ROOT):
        dirs[:] = [d for d in dirs if d not in EXCLUDE_DIRS]
        for file in files:
            ext = os.path.splitext(file)[1].lower()
            if ext in EXCLUDE_EXTS:
                continue
            if file in EXCLUDE_FILES:
                continue
            if file.startswith("AZenith-"):
                continue
            full = os.path.join(cur_root, file)
            rel = os.path.relpath(full, ROOT).replace("\\", "/")
            zf.write(full, f"garnet-fas/{rel}")

print("Packaged Source ZIP:", src_zip, os.path.getsize(src_zip), "bytes")
