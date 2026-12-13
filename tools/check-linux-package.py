"""Check the extracted Linux package against Ubuntu 22.04's runtime libraries."""

import re
import subprocess
import sys
from pathlib import Path

# A runner can have a newer libstdc++ than a stock desktop. Check plugins too,
# since ldd on the executable misses libraries loaded after startup.
LIMITS = {"GLIBC": (2, 35), "GLIBCXX": (3, 4, 30), "CXXABI": (1, 3, 13)}


def main(package: Path) -> None:
    errors = []
    for required in ["lib/libxcb-cursor.so.0", "licenses/libxcb-cursor0.txt"]:
        if not (package / required).is_file():
            errors.append(f"Missing {required}")
    for path in [package / "bin/fsed", *sorted(package.rglob("*.so*"))]:
        info = subprocess.check_output(["readelf", "--version-info", path], text=True)
        for name, version in set(re.findall(r"\b(GLIBC|GLIBCXX|CXXABI)_([0-9.]+)", info)):
            if tuple(map(int, version.split("."))) > LIMITS[name]:
                errors.append(f"{path.relative_to(package)} requires {name}_{version}")
    if errors:
        sys.exit("Incompatible with Ubuntu 22.04:\n" + "\n".join(sorted(errors)))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
