#!/usr/bin/env python3
"""Publish dated source/HEAD snapshots for sibling sites; never build Apps or use the network.

The sites consume their own checked-in Markdown/JSON only. This optional maintainer
command reuses the source-counting policy here without coupling their builds to Aède.
"""
import argparse
import importlib.util
import json
from pathlib import Path

_SPEC = importlib.util.spec_from_file_location("project_statistics", Path(__file__).with_name("project-stats.py"))
stats = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(stats)

PROJECTS = {
    "phemios": ("Phémios", ("core", "crates", "src", "src-tauri", "packages", "scripts", "tools", "site", "tests", "docs/components"), "docs/manual/en", "docs/manual/fr"),
    "flaccompagnon": ("FlacCompagnon", ("core", "services", "spectrogram", "cli", "src", "src-tauri", "scripts", "tools", "site", "tests"), "docs", "docs/fr"),
}


def publish(root, project):
    name, scope, english, french = PROJECTS[project]
    root = root.resolve()
    if not (root / "Cargo.toml").is_file() or not (root / "site").is_dir():
        raise ValueError("Expected the selected project's repository root")
    sources = {p: stats.read_bytes(p) for directory in scope for p in stats.files_under(root / directory) if p.suffix in stats.LANGUAGES}
    total = stats.empty_count()
    languages = {}
    for path, data in sources.items():
        count = stats.line_counts(data, path)
        stats.add_count(total, count)
        stats.add_count(languages.setdefault(stats.LANGUAGES[path.suffix], stats.empty_count()), count)
    history = stats.git_history(root)
    if history["status"] != "complete":
        raise ValueError("A complete local Git history is required to publish a commit total")
    report = {
        "schema_version": 1, "project": name, "generated_at": stats.utc_now(),
        "revision": history["revision"], "commits_reachable_from_head": history["reachable_from_head"],
        "source_roots": list(scope), "source": total, "by_language": dict(sorted(languages.items())),
        "source_fingerprint": stats.fingerprint(root, sources),
        "line_definition": stats.LINE_DEFINITION,
        "scope_note": "Authored working-tree source, including local edits; HEAD commit count excludes uncommitted changes. Dependencies, generated output, hidden files, Markdown, JSON, manifests, lockfiles and binary assets are excluded. No test execution count is inferred from source lines.",
    }
    (root / "site/project-statistics.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    for language, folder in (("en", english), ("fr", french)):
        is_fr = language == "fr"
        number = lambda n: f"{n:,}".replace(",", " " if is_fr else ",")
        lines = ["# " + ("Statistiques du projet" if is_fr else "Project statistics"), "",
                 ("Instantané généré le " if is_fr else "Snapshot generated on ") + report["generated_at"] + ".", "",
                 "- " + ("Fichiers source : " if is_fr else "Source files: ") + number(total["files"]),
                 "- " + ("Lignes physiques : " if is_fr else "Physical lines: ") + number(total["physical_lines"]),
                 "- " + ("Lignes non vides : " if is_fr else "Nonblank lines: ") + number(total["nonblank_lines"]),
                 "- " + ("Commits accessibles depuis HEAD : " if is_fr else "Commits reachable from HEAD: ") + number(history["reachable_from_head"]), "",
                 ("Les lignes physiques comprennent les commentaires et les lignes vides. Le périmètre couvre les sources rédigées du moteur, de l’interface, des tests, des outils et du site, y compris les modifications locales non committées. Les dépendances tierces, sorties générées, fichiers cachés, documents Markdown, JSON, manifests, fichiers de verrouillage et médias sont exclus. Ce total ne mesure ni la qualité ni les performances." if is_fr else "Physical lines include comments and blank lines. The scope covers authored engine, frontend, test, tool and website sources, including local uncommitted changes. Third-party dependencies, generated output, hidden files, Markdown, JSON, manifests, lockfiles and media are excluded. This total measures neither quality nor performance."), "",
                 ("Le nombre de commits comprend tous les ancêtres de HEAD, merges compris, dans l’historique local complet. Il ne compte pas les modifications non committées et ne représente pas le nombre de commits déjà publiés. Aucun nombre de tests réussis n’est déduit de ce relevé." if is_fr else "The commit count includes all HEAD ancestors and merges in the complete local history. It excludes uncommitted changes and does not represent the number of already published commits. No passing-test count is inferred from this inventory."), "",
                 "## " + ("Par langage" if is_fr else "By language"), ""]
        lines.extend(f"- {label}: {number(value['physical_lines'])}" for label, value in sorted(languages.items()))
        lines.extend(["", "## " + ("Reproduire le relevé" if is_fr else "Reproduce the inventory"), "",
                      ("Les sites se construisent indépendamment à partir de cet instantané conservé dans leur dépôt. La commande facultative de maintenance réutilise le compteur d’Aède :" if is_fr else "The sites build independently from this retained repository snapshot. The optional maintainer command reuses Aède's source counter:"), "", "```sh", f"python3 ../aede/tools/publish-sibling-statistics.py --root . --project {project}", "```", "",
                      ("Périmètre : " if is_fr else "Scope: ") + ", ".join(f"`{s}/`" for s in scope) + ".", "",
                      ("Révision HEAD : " if is_fr else "HEAD revision: ") + f"`{history['revision']}`.", "",
                      "[JSON](" + "../../project-statistics.json" + ")", ""])
        target = root / folder / "project-statistics.md"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text("\n".join(lines), encoding="utf-8")
    print(f"{name}: {total['physical_lines']} physical lines, {total['nonblank_lines']} nonblank, {total['files']} files, {history['reachable_from_head']} commits")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--project", choices=PROJECTS, required=True)
    args = parser.parse_args()
    publish(args.root, args.project)
