# restore — Restaurer une sauvegarde

restore lit une sauvegarde Aède et présente chaque magasin qu’il peut remplacer avant confirmation. Un magasin lisible présent remplace son équivalent actuel. Un magasin absent ou non pris en charge reste intact, jamais supprimé. C’est un remplacement, contrairement aux imports notes/rules qui fusionnent.

Une partie personnelle doit respecter les limites de 64 Mio de son entrée et de sa représentation persistante normalisée avant d’être considérée comme lisible. Les valeurs par défaut ajoutées aux anciens documents comptent aussi. Une partie trop volumineuse est signalée comme illisible et préserve le magasin personnel actuel ; les autres parties compatibles restent restaurables indépendamment.

Pour les données personnelles sous SQLite, l’aperçu indique `personal.sqlite3`. Si un journal de récupération est présent, l’aperçu vérifie l’en-tête d’application Aède et la récupération attend la confirmation. La base personnelle est préparée avant le remplacement des autres magasins.

Un catalogue compatible présent dans la sauvegarde peut remplacer un fichier SQLite actif corrompu sans rebasculer la destination vers JSON. Un journal de récupération laissé par une indexation interrompue est traité avant de remplacer le fichier principal ; si cette récupération échoue, le remplacement est refusé pour éviter de rejouer l’ancien journal sur le fichier restauré. Les autres cibles illisibles sans cette récupération en attente conservent leur politique de remplacement explicite.

Si l’archive contient un catalogue et que des fichiers de récupération SQLite subsistent alors que la base principale est absente ou que son en-tête ne porte pas l’identifiant d’application d’Aède, la restauration signale le conflit avant de demander confirmation. Une archive sans catalogue peut toujours restaurer les autres magasins. Si l’archive contient le catalogue et les références d’intégrité, le catalogue est remplacé en premier. Si ce remplacement échoue, par exemple parce qu’un lecteur SQLite utilise encore le journal WAL, les références d’intégrité actuelles sont conservées.

Aède refuse une archive qui change pendant son ouverture ou sa lecture. Sous Unix, ce contrôle couvre aussi les réécritures détectables qui conservent la taille et la date de modification de l’archive.

Aède refuse aussi une archive contenant des clés JSON en double, y compris à l’intérieur d’un magasin et lorsque des clés équivalentes utilisent des échappements différents. Ce contrôle précède tout remplacement de données.

Arrêter le serveur pour une récupération réelle. Sauvegarder les données actuelles avant pour revenir en arrière. Pour un essai, utiliser un dossier --data vide distinct et examiner son contenu avant la production. --yes saute volontairement la confirmation.

Restaurer les comptes conserve propriétaires stables et vérificateurs des mots de passe, mais renouvelle l’époque des identifiants pour invalider toutes les anciennes sessions. Les versions 1 et 2, sans comptes, laissent les identifiants existants intacts. Destinations de comptes et archives avec identifiants exigent des permissions Unix privées. [Reset](reset.md) préserve aussi les comptes.

Une sauvegarde des seuls comptes peut réparer un fichier de comptes illisible lorsqu’aucune règle parentale n’est configurée. Le fichier parental vide éventuellement présent est conservé.

La version 4 peut aussi restaurer les règles parentales des administrateurs et les compteurs d’écoute. Cette partie remplace `parental.json` uniquement si elle est présente et prise en charge ; une ancienne sauvegarde ou une partie parentale absente ou illisible conserve les règles et compteurs actuels. Une règle restaurée s’applique au prochain contrôle authentifié ; la restauration ne lance jamais de lecture. Les réservations conservées restent comptées de manière prudente, et les sessions suivent toujours la règle distincte de restauration des comptes ci-dessus. Les destinations et sauvegardes parentales exigent les mêmes permissions privées que les identifiants.

Le catalogue est une photographie de la date de sauvegarde. Exécuter scan ensuite pour rapprocher musique ajoutée/retirée, toutes les racines accessibles. restore ne récupère pas l’audio absent, non inclus. Un fichier illisible ou sans magasin restaurable est refusé.

La version 5 ajoute les références d’intégrité originales (MD5/SHA-256), les dernières observations et les points de reprise. Les anciennes sauvegardes préservent ce magasin lorsqu’il est absent. Une référence illisible empêche une sauvegarde incomplète ; une restauration est refusée pendant un contrôle global en cours. Les observations initiales ne certifient pas le rip du CD.

Une partie d’intégrité compatible peut être restaurée seule. L’aperçu indique la destination réelle de chaque magasin inclus, y compris les références d’intégrité. Les photographies physiques gérées sont décrites séparément, car elles occupent plusieurs fichiers ; elles ne décalent pas les destinations des magasins et ne masquent pas la dernière partie.

À partir de la version 6, chaque original photo doit correspondre à une référence dans l’inventaire physique de la même archive. Un original manquant ou en trop, ou des métadonnées de photo différentes, bloque la restauration avant tout remplacement de magasin.

Une liste de photos vide ne constitue pas une partie restaurable.

Une partie d’intégrité dont l’enregistrement dépasserait la limite de 64 Mio est signalée comme illisible dans l’aperçu. Les références actuelles sont conservées et le catalogue ainsi que les autres parties compatibles peuvent être restaurés.

## Syntaxe et arguments

```text
aede restore <file>
```

Exactement un fichier ordinaire de sauvegarde Aède existant ; pas un dossier musical, fichier spécial, CSV ou rapport FlacCompagnon. Les arguments supplémentaires sont refusés.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--yes` | Accepter la confirmation demandée par cette commande. Vérifier l’opération auparavant ; réserver aux exécutions automatisées maîtrisées. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede restore aede-backup.aede --data "/path/to/rehearsal-data"
aede restore aede-backup.aede
```

## Résultat et erreurs

Avant confirmation, chaque magasin indique remplacement des données actuelles, création ou conservation sans changement. Toutes les destinations incluses sont vérifiées d’abord : liens finaux et fichiers non ordinaires sont refusés, et l’archive d’entrée ne peut pas être un magasin remplacé. Une destination ultérieure déjà invalide laisse donc tous les magasins actuels intacts. Les parties invalides ou non prises en charge sont ignorées individuellement ; les parties compatibles restent restaurables.

Le bilan indique le nombre de magasins restaurés, la date du catalogue sauvegardé et les chemins surveillés indisponibles en tant que dossiers sur cette machine. Cela inclut les chemins occupés par un fichier ordinaire. Rendre ces dossiers accessibles avant de scanner pour rafraîchir leurs entrées. Le scan conserve une racine temporairement indisponible sans la rafraîchir. Refuser la confirmation renvoie “nothing was restored” ; bundle illisible ou sans magasin compatible : erreur. Chaque magasin est remplacé atomiquement, mais un échec d’écriture imprévu après une première publication peut encore laisser une restauration partielle. Sauvegarder les données actuelles et arrêter les écritures concurrentes avant ; ce n’est pas une transaction unique pour tous les magasins.

## Pour continuer

[backup](backup.md), [scan](scan.md).

Guide détaillé existant : [operating.md](../../operating.md).
