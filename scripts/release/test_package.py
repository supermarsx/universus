"""Run with python scripts/release/test_package.py, without compiling Rust."""
import hashlib
import os
from pathlib import Path
import shutil
import tarfile
import tempfile
import unittest
import zipfile

from package import package, output, PROGRAMS


class Bundles(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(temporary.name)
        Path("license.md").write_text("licence")
        Path("docs").mkdir()
        Path("docs/standalone.md").write_text("guide")
        self.bins = Path("bins")
        self.bins.mkdir()
        for program in PROGRAMS:
            for suffix in ("", ".exe"):
                (self.bins / (program + suffix)).write_text(program)
        (self.bins / ".env").write_text("must not be distributed")

    def verify_sums(self, dest):
        sums, = dest.glob("*.sha256")
        files = sorted(child for child in dest.iterdir() if child != sums)
        expected = "".join(f"{hashlib.sha256(file.read_bytes()).hexdigest()}  {file.name}\n" for file in files)
        self.assertEqual(sums.read_bytes(), expected.encode("ascii"))

    def test_portable(self):
        for system in ("macos", "windows"):
            for arch in ("x64", "arm64"):
                dest = Path(system + arch)
                package("1.2.3", system, arch, self.bins, dest, smoke=False)
                stem = f"universus-v1.2.3-{system}-{arch}"
                names = {"license.md", "standalone.md"}
                if system == "windows":
                    names.update(name + ".exe" for name in PROGRAMS)
                    with zipfile.ZipFile(dest / f"{stem}.zip") as archive:
                        self.assertEqual(set(archive.namelist()), {f"{stem}/{n}" for n in names})
                        self.assertIsNone(archive.testzip())
                else:
                    names.update(PROGRAMS)
                    with tarfile.open(dest / f"{stem}.tar.gz") as archive:
                        self.assertEqual({f.name for f in archive if f.isfile()}, {f"{stem}/{n}" for n in names})
                        for name in PROGRAMS:
                            self.assertEqual(archive.getmember(f"{stem}/{name}").mode & 0o777, 0o755)
                self.verify_sums(dest)

    def test_fail_closed(self):
        dest = Path("out")
        with self.assertRaises(ValueError):
            package("../other", "macos", "x64", self.bins, dest, smoke=False)
        (self.bins / "universus-local").unlink()
        with self.assertRaises(FileNotFoundError):
            package("1.2.3", "macos", "x64", self.bins, dest, smoke=False)
        self.assertFalse(list(dest.iterdir()))

    @unittest.skipUnless(shutil.which("rpmbuild") and shutil.which("dpkg-deb"), "Linux packaging tools")
    def test_native(self):
        arch = {"amd64": "x64", "arm64": "arm64"}[output("dpkg", "--print-architecture")]
        for name in PROGRAMS:
            shutil.copy("/usr/bin/true", self.bins / name)
        dest = Path("out")
        package("0.0.0+build.123", "linux", arch, self.bins, dest)
        self.assertEqual({file.suffix for file in dest.iterdir()}, {".deb", ".rpm", ".gz", ".sha256"})
        self.verify_sums(dest)


if __name__ == "__main__":
    unittest.main()
