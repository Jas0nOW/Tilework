"""Write the winget manifest of a published Tilework release.

Usage: python scripts/winget-manifest.py 0.5.0 [output-root]

Reads the installer hash and date from the GitHub release (needs `gh`). Submitting
the result to microsoft/winget-pkgs is a separate, manual step.
"""
import json
import pathlib
import subprocess
import sys

REPO = "Jas0nOW/Tilework"
IDENTIFIER = "Jas0nOW.Tilework"
INSTALLER = "Tilework-Setup-x64.exe"
SCHEMA = "1.28.0"
PRODUCT_CODE = "{AC539AC6-9BC0-4D2B-9B89-3D739FF1342C}_is1"  # packaging/Tilework.iss AppId


def header(kind):
    return (f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.{kind}.{SCHEMA}.schema.json\n\n"
            f"PackageIdentifier: {IDENTIFIER}\n")


def footer(kind):
    return f"ManifestType: {kind}\nManifestVersion: {SCHEMA}\n"


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    version = sys.argv[1].removeprefix("v")
    root = pathlib.Path(sys.argv[2] if len(sys.argv) > 2 else "packaging/output/winget")
    release = json.loads(subprocess.check_output(
        ["gh", "release", "view", f"v{version}", "-R", REPO, "--json", "assets,publishedAt,isDraft"],
        encoding="utf-8"))
    if release["isDraft"]:
        sys.exit(f"v{version} is still a draft: winget needs a public download.")
    digest = next(a["digest"] for a in release["assets"] if a["name"] == INSTALLER)
    sha256 = digest.removeprefix("sha256:").upper()

    folder = root / "manifests" / "j" / "Jas0nOW" / "Tilework" / version
    folder.mkdir(parents=True, exist_ok=True)

    files = {
        f"{IDENTIFIER}.yaml": header("version")
        + f"PackageVersion: {version}\nDefaultLocale: en-US\n" + footer("version"),
        f"{IDENTIFIER}.installer.yaml": header("installer")
        + f"""PackageVersion: {version}
MinimumOSVersion: 10.0.19045.0
InstallerType: inno
Scope: user
ElevationRequirement: elevationProhibited
UpgradeBehavior: install
ProductCode: '{PRODUCT_CODE}'
ReleaseDate: {release["publishedAt"][:10]}
Installers:
- Architecture: x64
  InstallerUrl: https://github.com/{REPO}/releases/download/v{version}/{INSTALLER}
  InstallerSha256: {sha256}
""" + footer("installer"),
        f"{IDENTIFIER}.locale.en-US.yaml": header("defaultLocale")
        + f"""PackageVersion: {version}
PackageLocale: en-US
Publisher: Tilework contributors
PublisherUrl: https://github.com/Jas0nOW
PublisherSupportUrl: https://github.com/{REPO}/issues
PackageName: Tilework
PackageUrl: https://github.com/{REPO}
License: MIT
LicenseUrl: https://github.com/{REPO}/blob/main/LICENSE
ShortDescription: Automatic window tiling for Windows.
Moniker: tilework
Tags:
- tiling
- window-manager
- productivity
ReleaseNotesUrl: https://github.com/{REPO}/releases/tag/v{version}
""" + footer("defaultLocale"),
    }
    for name, text in files.items():
        (folder / name).write_text(text, encoding="utf-8", newline="\n")
    print(folder)


if __name__ == "__main__":
    main()
