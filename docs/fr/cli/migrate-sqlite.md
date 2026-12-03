# migrate-sqlite — Activer le catalogue SQLite intégré

```sh
aede migrate-sqlite --data "/chemin/vers/les-données-aede"
```

Aède crée `catalog.sqlite3` à partir de la bibliothèque du dossier choisi et conserve `catalog.json` comme copie d’avant migration. La commande accepte aussi un dossier vide pour choisir SQLite avant le premier scan. Un nouvel appel indique le format déjà choisi. Si une transaction d’indexation a été interrompue, cette commande et le démarrage du serveur laissent SQLite récupérer son journal sous le verrou de rédaction, puis valident le catalogue avant de reconstruire les index. Les lectures seules ne réalisent pas cette récupération.

Les scans suivants et le serveur utilisent le catalogue sélectionné. La [sauvegarde](backup.md) et la [restauration](restore.md) portables fonctionnent avec les deux formats. Voir la [documentation SQLite et les mesures](../../coding/sqlite-track-prototype.md).
