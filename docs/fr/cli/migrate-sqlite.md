# migrate-sqlite — Activer le catalogue SQLite intégré

```sh
aede migrate-sqlite --data "/chemin/vers/les-données-aede"
```

Aède crée `catalog.sqlite3` à partir de la bibliothèque du dossier choisi et conserve `catalog.json` comme copie d’avant migration. La commande accepte aussi un dossier vide pour choisir SQLite avant le premier scan. Les bases SQLite au schéma 1 passent aux tables dédiées et typées du schéma 2 dans une seule transaction, après création d’une copie protégée `catalog-v1-N.sqlite3.bak` incluant les pages WAL validées. Un nom déjà occupé est écarté même s’il s’agit d’un lien dont la cible est indisponible. La migration conserve les identifiants, les clés, l’ordre des données et les fichiers JSON personnels ou de comptes.

Avec le schéma 2, la commande peut réparer des index dérivés manquants tout en conservant les données du graphe et la révision du catalogue. Si une transaction d’indexation a été interrompue, cette commande et le démarrage du serveur vérifient l’identifiant d’application d’Aède dans le fichier principal avant de laisser SQLite récupérer son journal sous le verrou d’écriture. Ils valident ensuite le catalogue avant de reconstruire les index. Les lectures seules ne réalisent pas cette récupération.

Si le fichier principal SQLite manque alors que des fichiers WAL, de mémoire partagée ou de journal de restauration sont encore présents, la migration refuse avant d’initialiser `conclusions.json` à partir de l’ancien catalogue.

En présence de fichiers de récupération, Aède garde le chemin SQLite comme catalogue actif et signale l’absence de la base. Le scan et les commandes de modification ne se rabattent pas sur l’instantané JSON. Lors d’une migration JSON vers SQLite, Aède prépare la nouvelle base avant d’extraire les anciennes conclusions dans leur fichier séparé.

Les scans suivants et le serveur utilisent le catalogue sélectionné. La [sauvegarde](backup.md) et la [restauration](restore.md) portables fonctionnent avec les deux formats. Voir la [documentation SQLite et les mesures](../../coding/sqlite-track-prototype.md).
