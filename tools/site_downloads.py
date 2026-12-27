"""Render direct links to uploaded installers in Aède's latest stable release."""

import re


RELEASES = "https://github.com/craft-and-code/aede/releases"
LATEST = RELEASES + "/latest"
PLATFORMS = (
    ("macos", "macOS", "Apple Silicon", "macOS-AppleSilicon.dmg", ".dmg"),
    ("windows", "Windows", "x64", "Windows-x64.msi", ".msi"),
    ("linux", "Linux", "x86_64", "Linux-x86_64.AppImage", ".AppImage"),
)


def download_button(language, release, *, primary=False):
    """Keep the CLI downloads accessible through the release link."""
    french = language == "fr"
    label = "Télécharger Aède" if french else "Download Aède"
    choose = "Choisir un système" if french else "Choose an operating system"
    all_releases = "Versions et CLI sur GitHub" if french else "Releases and CLI on GitHub"
    release = release if isinstance(release, dict) else {}
    tag = release.get("tag_name")
    assets = release.get("assets")
    valid = (isinstance(tag, str) and re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag)
             and release.get("draft") is False and release.get("prerelease") is False
             and isinstance(assets, list))
    files = {a["name"] for a in assets if isinstance(a, dict)
             and a.get("state") == "uploaded" and isinstance(a.get("name"), str)} if valid else set()
    options = []
    for kind, name, architecture, suffix, extension in PLATFORMS:
        filename = f"aede-App-{tag[1:]}-{suffix}" if valid else ""
        href, direct = LATEST, ""
        if filename in files:
            href = f"{RELEASES}/download/{tag}/{filename}"
            direct = f' data-installer="{kind}" aria-label="{label} {"pour" if french else "for"} {name} · {architecture}"'
        options.append(f'<a href="{href}"{direct}>'
                       f'<img class="download-os-icon" src="assets/download-{kind}.svg" alt="" width="16" height="16">'
                       f'<span>{name}<small>{architecture} · {extension}</small></span></a>')
    anchor = ' id="telechargement"' if primary else ""
    return f'''<div class="download-control"{anchor}>
      <a class="button button-impact download-main" href="{LATEST}">{label}</a>
      <details class="download-options" name="download-options">
        <summary aria-label="{choose}" title="{choose}"><span class="download-chevron" aria-hidden="true"></span></summary>
        <div class="download-menu">
          {"".join(options)}
          <a class="download-releases" href="{RELEASES}">{all_releases}</a>
        </div>
      </details>
    </div>'''
