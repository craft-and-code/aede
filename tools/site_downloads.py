"""Render direct links to uploaded installers in Aède's latest stable release."""

import re


RELEASES = "https://github.com/craft-and-code/aede/releases"
LATEST = RELEASES + "/latest"
PLATFORMS = (
    ("macos", "macOS", "Apple Silicon", "macOS-AppleSilicon.dmg", ".dmg"),
    ("windows", "Windows", "x64", "Windows-x64.msi", ".msi"),
    ("linux", "Linux", "x86_64", "Linux-x86_64.AppImage", ".AppImage"),
)


def stable_release_tag(release):
    if not isinstance(release, dict) or release.get("draft") is not False or release.get("prerelease") is not False:
        return None
    tag = release.get("tag_name")
    if isinstance(tag, str) and re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        return tag
    return None


def release_badge(release):
    """Publish the README badge from the same metadata as the installer links."""
    version = stable_release_tag(release) or "latest release"
    label_width = 62
    value_width = len(version) * 7 + 12
    width = label_width + value_width
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="20" role="img" aria-labelledby="badge-title">
  <title id="badge-title">download: {version}</title>
  <clipPath id="badge-shape">
    <rect width="{width}" height="20" rx="3"/>
  </clipPath>
  <g clip-path="url(#badge-shape)">
    <rect width="{width}" height="20" fill="#555"/>
    <rect x="{label_width}" width="{value_width}" height="20" fill="#e8fa52"/>
  </g>
  <g font-family="Verdana, sans-serif" font-size="11" text-anchor="middle">
    <text fill="#fff" x="{label_width / 2}" y="14">download</text>
    <text fill="#0e0e0d" x="{label_width + value_width / 2}" y="14">{version}</text>
  </g>
</svg>
'''


def download_button(language, release, *, primary=False):
    """Keep the CLI downloads accessible through the release link."""
    french = language == "fr"
    label = "Télécharger Aède" if french else "Download Aède"
    choose = "Choisir un système" if french else "Choose an operating system"
    all_releases = "Versions et CLI sur GitHub" if french else "Releases and CLI on GitHub"
    tag = stable_release_tag(release)
    assets = release.get("assets") if tag else None
    files = {a["name"] for a in assets if isinstance(a, dict)
             and a.get("state") == "uploaded" and isinstance(a.get("name"), str)} if isinstance(assets, list) else set()
    options = []
    for kind, name, architecture, suffix, extension in PLATFORMS:
        filename = f"aede-App-{tag[1:]}-{suffix}" if tag else ""
        href, direct = LATEST, ""
        if filename in files:
            href = f"{RELEASES}/download/{tag}/{filename}"
            direct = f' data-installer="{kind}" aria-label="{label} {"pour" if french else "for"} {name} · {architecture}"'
        options.append(f'<a href="{href}"{direct}>'
                       f'<img class="download-os-icon" src="assets/download-{kind}.svg" alt="" width="16" height="16">'
                       f'<span>{name}<small>{architecture} · {extension}</small></span></a>')
    anchor = ' id="telechargement"' if primary else ""
    return f'''<div class="download-control"{anchor}>
      <a class="button download-main" href="{LATEST}">{label}</a>
      <details class="download-options" name="download-options">
        <summary aria-label="{choose}" title="{choose}"><span class="download-chevron" aria-hidden="true"></span></summary>
        <div class="download-menu">
          {"".join(options)}
          <a class="download-releases" href="{RELEASES}">{all_releases}</a>
        </div>
      </details>
    </div>'''
