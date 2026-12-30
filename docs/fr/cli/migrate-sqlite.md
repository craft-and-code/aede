# migrate-sqlite — Activer le catalogue SQLite intégré

```sh
aede migrate-sqlite --data "/chemin/vers/les-données-aede"
```

Aède crée `catalog.sqlite3` à partir de la bibliothèque du dossier choisi et conserve `catalog.json` comme copie d’avant migration. La commande accepte aussi un dossier vide pour choisir SQLite avant le premier scan. Les bases SQLite au schéma 1 passent aux tables dédiées et typées du schéma 2 dans une seule transaction, après création d’une copie protégée `catalog-v1-N.sqlite3.bak` incluant les pages WAL validées. Aède écarte les noms déjà occupés, y compris les liens dont la cible est indisponible et les noms pour lesquels il reste un fichier SQLite `-wal`, `-shm` ou `-journal`. La migration conserve les identifiants, les clés, l’ordre des données et les fichiers JSON personnels ou de comptes.

Si `catalog.json` est un lien symbolique vers un catalogue lisible, le lien et sa cible restent en place. Si la cible est absente ou illisible, la migration s’arrête avant de créer le catalogue SQLite ou d’extraire les conclusions intégrées au JSON.

Les lectures JSON et SQLite indexées refusent les chemins vides ou contenant le caractère nul dans les racines et les exclusions. Lorsqu’un ancien catalogue ne comporte pas de table des enregistrements, chaque enregistrement reconstruit reprend le premier ISRC renseigné parmi ses pistes.

Avec le schéma 2, la commande peut réparer des index dérivés manquants tout en conservant les données du graphe et la révision du catalogue. Si une transaction d’indexation a été interrompue, cette commande et le démarrage du serveur vérifient l’identifiant d’application d’Aède dans le fichier principal avant de laisser SQLite récupérer son journal sous le verrou d’écriture. Ils valident ensuite le catalogue avant de reconstruire les index. Les lectures seules ne réalisent pas cette récupération.

Si le fichier principal SQLite manque alors que des fichiers WAL, de mémoire partagée ou de journal de restauration sont encore présents, la migration refuse avant d’initialiser `conclusions.json` à partir de l’ancien catalogue.

En présence de fichiers de récupération, Aède garde le chemin SQLite comme catalogue actif et signale l’absence de la base. Le scan et les commandes de modification ne se rabattent pas sur l’instantané JSON. Lors d’une migration JSON vers SQLite, Aède prépare la nouvelle base avant d’extraire les anciennes conclusions dans leur fichier séparé.

Les scans suivants et le serveur utilisent le catalogue sélectionné. La [sauvegarde](backup.md) et la [restauration](restore.md) portables fonctionnent avec les deux formats. Voir la [documentation SQLite et les mesures](../../coding/sqlite-track-prototype.md).

## Données personnelles

Utilisez une version compatible d’Aède et le dossier de données du serveur. Arrêtez les anciens moteurs avant de commencer. La commande sans argument agit uniquement sur le catalogue. Le stockage personnel se choisit séparément à partir d’un `user.json` existant.

```sh
aede migrate-sqlite personal --data "/chemin/vers/les-données-aede"
```

Sous verrou d’écriture, Aède valide le document, prépare `personal.sqlite3`, vérifie son intégrité et compare les données personnelles reconstituées avant activation. Il conserve le fichier d’origine dans une copie privée `personal-before-NNN.json.bak`. Le fichier `user.json` actif contient alors un marqueur de format que les anciens moteurs refusent. Les noms de sauvegarde déjà occupés sont écartés. Gardez les deux fichiers actifs ensemble et protégez aussi les copies. Les identifiants de connexion et le contrôle parental restent séparés.

La migration refuse les clés JSON en double, y compris les graphies échappées d’une même clé, avant d’activer une base ou d’écrire un instantané de migration.

Pour revenir au JSON avant d’utiliser un ancien moteur, exécutez la commande suivante avec la version récente d’Aède.

```sh
aede migrate-sqlite personal-json --data "/chemin/vers/les-données-aede"
```

Cette commande exporte les **données à jour** et conserve une copie `personal-before-NNN.sqlite3.bak`. Le système de fichiers doit accepter les liens physiques. Si une interruption laisse deux copies identiques, relancez la même commande. Si les copies divergent ou si la base active manque, l’opération s’arrête. Conservez tous les fichiers pour la récupération. Les sauvegardes portables gardent le format JSON existant.

## Scans suivants

Pour des modifications limitées aux métadonnées de fichiers ou aux titres de pistes et d’enregistrements, Aède peut mettre à jour une copie temporaire du catalogue SQLite. Il compare le graphe dans l’ordre, actualise les index de recherche et de navigation concernés, puis contrôle la base avant publication. Un changement de composition, de numérotation ou de structure entraîne une reconstruction complète. Prévoyez la place pour une deuxième base dans les deux cas.
