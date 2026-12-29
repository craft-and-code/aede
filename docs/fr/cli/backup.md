# backup — Sauvegarder les données

backup crée un fichier versionné contenant catalogue, conclusions, données personnelles, preuves de sources et comptes lisibles. Il fonctionne même avec seulement certains magasins ; notes ou comptes sans catalogue valent aussi une sauvegarde. Le résumé distingue contenu présent, absent ou illisible.

Chaque magasin est lu indépendamment. Un fichier séparé de conclusions illisible est signalé et omis de la sauvegarde, sans omettre un catalogue ni les autres magasins lisibles. Ses octets d’origine restent intacts ; en conserver une copie séparée si une récupération est nécessaire.

Une archive partielle indique quels magasins étaient illisibles lors de la sauvegarde. `restore` les distingue des magasins qui étaient absents.

Si le fichier JSON du catalogue, des conclusions, des données personnelles ou des sources est un lien symbolique dont la cible est indisponible, la sauvegarde indique que ce magasin est illisible. Les autres magasins lisibles peuvent toujours être sauvegardés.

Si des fichiers de récupération subsistent alors que le catalogue SQLite est absent ou que son en-tête est illisible, la sauvegarde signale le catalogue comme illisible. Le catalogue JSON hérité est écarté et les autres magasins lisibles peuvent être sauvegardés.

La version 3 inclut les vérificateurs salés des mots de passe, jamais les sessions. Une sauvegarde avec identifiants exige des permissions Unix privées, y compris pour remplacer une destination existante (`chmod 600`). Les anciennes versions restent lisibles. Voir [accounts](accounts.md).

Choisir un nom explicite et conserver une copie hors de l’ordinateur ou du NAS. Si le fichier existe, Aède demande une confirmation avant de l’écraser. Pour une nouvelle destination, la publication préserve par défaut tout fichier qui apparaît à cet emplacement pendant la capture. Cette opération atomique nécessite les liens physiques sur le volume de destination. Sur un volume sans liens physiques, `--yes` autorise explicitement le remplacement atomique et évite la demande de confirmation. Un dossier entièrement vide produit une erreur plutôt qu’une sauvegarde trompeuse.

Le dossier parent de la destination doit déjà exister. Aède refuse ses magasins actifs, ses verrous, le dossier des photos de la collection physique, les fichiers audio existants, les liens symboliques finaux et les fichiers spéciaux, même avec `--yes`. L’archive complète passe par un fichier temporaire isolé avant remplacement atomique. Un autre nom lié au même fichier conserve ses octets d’origine. Sous Unix, une nouvelle sauvegarde est réservée à son propriétaire et un remplacement conserve les permissions existantes. Cela ne garantit pas la durabilité après une coupure de courant.

Le sous-dossier `eac` des données Aède est réservé aux observations d’extraction conservées. Il ne peut pas servir de destination à une sauvegarde.

Aède demande au système de synchroniser l’archive temporaire avant de remplacer la destination. Si cette opération signale une erreur d’écriture, la sauvegarde précédente reste en place.

Si le dossier de destination disparaît avant la création du fichier temporaire, l’écriture échoue sans recréer ce dossier.

Les réservations des stores et verrous couvrent aussi les variantes de casse ASCII ambiguës avant la création de ces fichiers/dossiers d’état. Voir les [règles de destination](options.md) ; la confirmation ne les contourne pas.

Le fichier ne contient ni audio ou vidéo original, ni visuels partagés de la bibliothèque, paroles annexes ou autres fichiers dérivés. Les sauvegarder séparément. Les photos gérées de la collection physique sont incluses depuis la version 6. Garder ce fichier privé : il peut inclure historique personnel et chemins absolus. Employer restore pour récupérer les données ; l’export simple du catalogue ne contient pas toutes les informations personnelles irremplaçables.

Une photo gérée manquante, illisible ou endommagée empêche la création ou le remplacement de la sauvegarde. Aède vérifie les originaux référencés lors de la capture, y compris pour les sauvegardes de compte, et refuse toute modification détectée pendant l’ouverture ou la lecture d’une photo.

Le catalogue faisant autorité est lu en JSON comme en SQLite ; la migration ne change pas le format portable de l’archive. Un ancien fichier JSON conservé n’est pas utilisé lorsque le catalogue SQLite existe. La restauration conserve le choix JSON/SQLite de la destination. Le document personnel complet contient les favoris, étoiles, notes, historiques, listes de lecture, collections, éditions préférées, exclusions, objets physiques et préférences de tous les comptes. L’export séparé des préférences de Phémios contient aussi ses abonnements podcasts, épisodes écoutés et articles enregistrés ; ces documents natifs sont hors des magasins d’Aède.

Contrairement à la récupération partielle explicitement signalée par cette CLI, l’API de l’opérateur technique refuse l’export d’une sauvegarde complète si un magasin existant est illisible. Les sessions de comptes ne peuvent pas exporter ou importer ces archives de toute l’installation ; Phémios utilise la sauvegarde personnelle distincte. Elle ne le remplace jamais silencieusement par une partie vide.


La version 4 inclut aussi les règles parentales et les compteurs d’écoute privés. Restaurer une ancienne sauvegarde préserve le magasin parental existant. Ces règles appartiennent aux administrateurs ; un import ordinaire des préférences Phémios ne peut pas les modifier. Une sauvegarde contenant ces données exige les mêmes permissions privées que les identifiants des comptes.

La version 5 ajoute les références d’intégrité originales (MD5/SHA-256), les dernières observations et les points de reprise. Les anciennes sauvegardes préservent ce magasin lorsqu’il est absent. Une référence illisible empêche une sauvegarde incomplète ; une restauration est refusée pendant un contrôle global en cours. Les observations initiales ne certifient pas le rip du CD.

## Syntaxe et arguments

```text
aede backup <file>
```

Exactement un fichier de destination en argument, pas --output. Les arguments supplémentaires sont refusés.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--yes` | Accepter la confirmation demandée par cette commande. Vérifier l’opération auparavant ; réserver aux exécutions automatisées maîtrisées. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede backup aede-backup.aede
aede backup "/Volumes/Backup/aede-2026-10.aede"
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[restore](restore.md), [export](export.md), [rules](rules.md).

Guide détaillé existant : [operating.md](../../operating.md).
