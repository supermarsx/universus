"""Bundle the two portable programs. Run from the repository root."""
import argparse
import hashlib
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import zipfile


PROGRAMS = ("universus", "universus-local")
ARCH = {"x64": ("amd64", "x86_64"), "arm64": ("arm64", "aarch64")}


def output(*args, cwd=None):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def linux_packages(stage, dest, version, arch, tmp):
    deb_arch, rpm_arch = ARCH[arch]
    if output("dpkg", "--print-architecture") != deb_arch:
        raise ValueError("Build native packages on the matching architecture")
    tree = tmp / "root"
    (tree / "usr/bin").mkdir(parents=True)
    docs = tree / "usr/share/doc/universus"
    docs.mkdir(parents=True)
    for name in PROGRAMS:
        shutil.copy(stage / name, tree / "usr/bin")
    shutil.copy(stage / "license.md", docs / "copyright")
    shutil.copy(stage / "standalone.md", docs)

    # Compute the real libc and other runtime requirements of both executables.
    (tmp / "debian").mkdir()
    (tmp / "debian/control").write_text("Source: universus\n\nPackage: universus\nArchitecture: any\n")
    deps = output("dpkg-shlibdeps", "-O", *(tree / "usr/bin" / name for name in PROGRAMS), cwd=tmp)
    depends = next(line.split("=", 1)[1] for line in deps.splitlines() if line.startswith("shlibs:Depends="))
    control = tree / "DEBIAN"
    control.mkdir()
    (control / "control").write_text(f"""Package: universus
Version: {version}-1
Architecture: {deb_arch}
Maintainer: Universus contributors <supermarsx@users.noreply.github.com>
Depends: {depends}
Description: Universus management CLI and standalone local demo server
""")
    deb = dest / f"universus_{version}-1_{deb_arch}.deb"
    subprocess.run(["dpkg-deb", "--root-owner-group", "--build", tree, deb], check=True)
    if output("dpkg-deb", "-f", deb, "Architecture") != deb_arch:
        raise ValueError("Unexpected Debian architecture")
    subprocess.run(["dpkg-deb", "-x", deb, tmp / "unpacked"], check=True)
    for name in PROGRAMS:
        if (tmp / "unpacked/usr/bin" / name).read_bytes() != (stage / name).read_bytes():
            raise ValueError(f"Bad Debian executable {name}")

    # Keep the distribution's normal automatic RPM shared library requirements.
    spec = tmp / "universus.spec"
    spec.write_text(f"""Name: universus
Version: {version}
Release: 1
Summary: Universus management CLI and standalone local demo server
License: MIT
%global debug_package %{{nil}}
%description
Includes universus and universus-local with an embedded game demo.
%install
mkdir -p "%{{buildroot}}"
cp -a "{tree}/usr" "%{{buildroot}}/"
%files
/usr/bin/universus
/usr/bin/universus-local
%doc /usr/share/doc/universus/standalone.md
%license /usr/share/doc/universus/copyright
""")
    subprocess.run(["rpmbuild", "-bb", "--define", f"_topdir {tmp}", spec], check=True)
    rpm = tmp / f"RPMS/{rpm_arch}/universus-{version}-1.{rpm_arch}.rpm"
    files = output("rpm", "-qpl", rpm).splitlines()
    if any(f"/usr/bin/{name}" not in files for name in PROGRAMS):
        raise ValueError("Missing RPM executable")
    shutil.copy(rpm, dest)


def portable_attributes(member):
    member.mode = 0o755 if member.isdir() or Path(member.name).name in PROGRAMS else 0o644
    member.uid = member.gid = 0
    member.uname = member.gname = "root"
    return member


def package(version, system, arch, binaries, dest, *, smoke=True):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:\+build\.[0-9]+)?", version):
        raise ValueError("Invalid distribution version")
    dest.mkdir(parents=True, exist_ok=False)
    stem = f"universus-v{version}-{system}-{arch}"
    with tempfile.TemporaryDirectory() as work:
        tmp = Path(work)
        stage = tmp / stem
        stage.mkdir()
        for name in PROGRAMS:
            file = name + (".exe" if system == "windows" else "")
            path = stage / file
            shutil.copyfile(binaries / file, path)
            path.chmod(0o755)
            if smoke:
                help_run = subprocess.run([path, "--help"], cwd=stage, check=True, timeout=30, capture_output=True)
                if not (help_run.stdout + help_run.stderr).strip():
                    raise ValueError(f"{name} returned no help text")
        for doc in ("license.md", "docs/standalone.md"):
            shutil.copy(doc, stage)
        if system == "windows":
            with zipfile.ZipFile(dest / f"{stem}.zip", "x", zipfile.ZIP_DEFLATED) as archive:
                for file in sorted(stage.iterdir()):
                    archive.write(file, f"{stem}/{file.name}")
        else:
            with tarfile.open(dest / f"{stem}.tar.gz", "x:gz") as archive:
                archive.add(stage, stem, filter=portable_attributes)
            if system == "linux":
                linux_packages(stage, dest.resolve(), version, arch, tmp)
    sums = []
    for file in sorted(dest.iterdir()):
        digest = hashlib.sha256(file.read_bytes()).hexdigest()
        sums.append(f"{digest}  {file.name}\n")
    (dest / f"{stem}.sha256").write_bytes("".join(sums).encode("ascii"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("system", choices=("linux", "macos", "windows"))
    parser.add_argument("arch", choices=ARCH)
    parser.add_argument("binaries", type=Path)
    parser.add_argument("dest", type=Path)
    package(**vars(parser.parse_args()))
