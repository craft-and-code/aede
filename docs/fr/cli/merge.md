# merge — Rapprocher deux noms d’artiste

merge enregistre votre décision qu’une écriture de nom doit être classée sous une autre. C’est une règle personnelle dans user.json, sans réécrire tags ni métadonnées externes. La première écriture cède à la seconde ; citer séparément chaque nom complet.

Le prochain scan reconstruit le graphe selon la règle. `--list` vérifie la destination actuelle, y compris si une règle déjà appliquée a été modifiée. `--forget PREMIER` vise une seule écriture source exacte. Un nouveau scan annule son effet dans le catalogue. Des noms encore absents peuvent être déclarés avant un scan, avec un avertissement pour signaler une faute possible. Un nom comme `!!!` conserve son écriture littérale.

Si le catalogue est absent ou illisible, `--list` affiche toujours les règles enregistrées, mais marque leur état d’application `not checked` (non vérifié). Exécuter `aede scan` pour obtenir un graphe lisible avant de vérifier leur effet.

La CLI lit, liste et retire seulement les décisions du propriétaire historique `local`, y compris celles transmises au scan. Les décisions des autres comptes restent privées et inchangées. La clé canonique exacte d’un artiste est prioritaire ; sinon un alias normalisé unique peut l’identifier. Un alias ambigu est refusé avant enregistrement et ne permet pas de contourner le refus des identifiants MusicBrainz différents.

Une nouvelle règle est refusée si elle relie deux identifiants MusicBrainz différents, y compris par l’intermédiaire d’autres règles locales en attente de scan. Un conflit d’identifiants se corrige à la source. `doctor` propose des rapprochements à examiner. Les règles sont personnelles. `--source` est refusé et `--list` et `--forget` désignent des opérations distinctes.

Des UUID valides qui diffèrent seulement par la casse désignent le même artiste, y compris dans un ancien catalogue conservant encore des lignes d’artistes distinctes. Les anciens identifiants non UUID gardent une comparaison littérale ; les identifiants enregistrés et les tags conservent leur écriture d’origine.

## Syntaxe et arguments

```text
aede merge <first> <second>
```

Action normale : exactement deux écritures citées séparément. Retrait : écriture dont la règle doit être oubliée.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--forget` | Retirer les données/décisions mémorisées dans cette portée. Aucun fichier audio n’est supprimé ni retagué. |
| `--list` | Lister les enregistrements ou décisions mémorisés au lieu du résumé/de l’opération habituelle. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede merge "O. Osbourne" "Ozzy Osbourne"
aede scan
aede merge --list
aede merge --forget "O. Osbourne"
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[scan](scan.md), [doctor](doctor.md), [rules](rules.md).

Guide détaillé existant : [library.md](../../library.md).
