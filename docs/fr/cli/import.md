# import — Importer des analyses

import lit les rapports JSON [FlacCompagnon](https://craft-and-code.github.io/FlacCompagnon/), y compris ceux d’artiste couvrant plusieurs albums. Il peut précéder le premier scan : les mesures se rattachent par chemin et attendent que la musique correspondante soit cataloguée. Il ne relance ni analyse acoustique ni réseau.

--list distingue résultats rattachés, en attente et obsolètes. --pending garde ceux sans fichier encore catalogué. --forget retire les analyses mémorisées sélectionnées ; avec --pending, seulement celles en attente. Les dossiers limitent --list, --pending et --forget --pending ; --forget seul refuse un dossier. L’import normal accepte des rapports ou des dossiers de rapports parcourus récursivement. --source limite à un outil.

--limit, --offset et --all concernent uniquement les listes --list/--pending en lecture seule ; l’import et le retrait les refusent. --forget est incompatible avec --list. --source filtre les listes et retraits mémorisés ; il est refusé lors de l’import de rapports. Ces vérifications précèdent la lecture ou la publication des fichiers de données.

La date de rapport la plus récente gagne lors d’un recouvrement, y compris quand des rapports en attente sont rattachés après un scan. Changer l’audio rend la mesure obsolète. Supprimer le rapport ensuite n’efface pas l’import. JSON mal formé, structure de rapport invalide, version incompatible ou chemin illisible sont signalés. Un objet report et un tableau files sont requis ; un tableau vide reste valide. Les anciens rapports sans version restent compatibles avec la version 0 ; une version présente doit être un entier non signé sur 32 bits. analyze produit de nouvelles mesures dans Aède.

Lorsqu’ils sont renseignés, le chemin du fichier, sa taille, sa date de modification et son MD5 doivent avoir des valeurs valides. La casse du MD5 ne change pas l’identification des octets. La détection automatique pendant le scan lit le champ `format` à la racine du rapport, près du début du fichier. Le scan et l’import explicite acceptent une marque UTF-8 (BOM) en tête du fichier.

Les tailles en octets et horodatages à partir de `2^53` doivent être écrits en JSON sous forme d’entiers non signés. Les anciennes écritures décimales de petits entiers, comme `42.0`, restent lisibles.

Les compteurs d’écrêtage suivent les mêmes règles. Le champ `clipping`, s’il est renseigné, doit être un objet ou une valeur nulle. Son indicateur `clipped` doit être un booléen ou une valeur nulle. Les mesures absentes ou nulles restent inconnues.

Chaque entrée de `report.files` doit être un objet JSON. Les anciens objets sans chemin restent ignorés. Une entrée d’un autre type entraîne le refus du rapport.

Les clés JSON répétées sont refusées dans tout le rapport, y compris les clés équivalentes écrites avec des séquences d’échappement Unicode.

Chaque fichier de rapport est limité à 64 Mio, comme dans FlacCompagnon. Une réassociation par MD5 exige que la taille et la date de modification du fichier actuel correspondent au catalogue, avec la précision disponible. Si le fichier a changé, un scan permet de mettre à jour sa fiche.

L’import et le retrait enregistrent les analyses dans `conclusions.json`. Un rapport vide ou un lot composé uniquement de résultats plus anciens ou obsolètes laisse intacts les fichiers de données existants.

Si Aède ne peut pas inspecter un chemin indiqué explicitement, il affiche ce chemin et l’erreur du système. La recherche récursive signale aussi le chemin et l’erreur lorsqu’un dossier, une entrée ou son type est illisible. Le parcours précède l’enregistrement des analyses. En cas d’échec, les données en place sont donc préservées, même si un autre rapport lisible a déjà été trouvé.

L’import d’un dossier ignore et compte les fichiers JSON valides dont le format est étranger à FlacCompagnon. Tout fichier nommé explicitement doit être un rapport FlacCompagnon. Un rapport malformé interrompt le lot avant l’enregistrement des analyses.

Un rapport indiqué directement et retrouvé pendant le parcours d’un dossier est lu une seule fois. Tout fichier indiqué explicitement doit être un rapport valide, même si le parcours l’a trouvé en premier.

Les noms de dossiers et de sources/outils du bilan d’import, de --list et de --pending sont affichés littéralement : les codes de couleur intégrés apparaissent sous forme d’échappements visibles. Les filtres comparent les noms mémorisés d’origine. Cet échappement d’affichage ne réécrit ni les rapports ni les analyses conservées.

## Syntaxe et arguments

```text
aede import <report…>
```

Mode normal : rapports JSON ou dossiers parcourus récursivement. Liste/attente/retrait en attente : dossiers facultatifs ; --forget seul sans dossier.

## Options de cette commande

Le retrait des analyses sélectionnées exige une confirmation, même avec `--pending` ou `--source`. La commande présente le répertoire de données effectif, les filtres et les nombres d’analyses rattachées/en attente. Un scan ne recrée pas ces mesures ; conserver les rapports d’origine ou une sauvegarde. Une annulation préserve les données. Si rien ne correspond, aucune confirmation ni réécriture n’a lieu. Voir la [migration des scripts](options.md#forgetting-data-and-migrating-scripts).

| Option | Effet |
| --- | --- |
| `--forget` | Retirer les données/décisions mémorisées dans cette portée. Aucun fichier audio n’est supprimé ni retagué. |
| `--yes` | Confirmer le retrait avec `--forget` sans question. Nécessaire pour un retrait automatisé ; refusé sans `--forget`. |
| `--pending` | Limiter les analyses importées à celles en attente d’un fichier scanné correspondant. Avec --forget, retirer seulement ces résultats. |
| `--list` | Lister les enregistrements ou décisions mémorisés au lieu du résumé/de l’opération habituelle. |
| `--source NAME` | Filtrer selon le nom de source/d’outil mémorisé. Employer les noms affichés dans la liste correspondante. |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede import "/path/to/artist-report.json"
aede import --list --all
aede import --pending
aede import --forget --pending
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[analyze](analyze.md), [scan](scan.md), [track](track.md).

Guide détaillé existant : [imported-analyses.md](../../imported-analyses.md).
