# missing — Repérer les albums manquants

missing compare les discographies MusicBrainz de confiance déjà récupérées à la collection locale. Lancer d’abord fetch --discography. Sans ces preuves, il explique que la comparaison est indisponible plutôt que prétendre la collection complète.

Un identifiant exact de groupe de parutions déjà présent dans le catalogue suffit à reconnaître un album possédé, y compris une édition classée sous un autre artiste principal. Une identification MusicBrainz de groupe fiable, attachée à un album local, peut fournir ce groupe en l’absence de tag. Le titre sert seulement de repli pour les albums de cet artiste sans identité de groupe non ambiguë ; deux titres identiques ne remplacent pas deux identités établies différentes. L’artiste doit toujours avoir un rayon commencé avant cette comparaison.

La casse d’un UUID ne change pas l’identité MusicBrainz. La comparaison reconnaît les variantes majuscules/minuscules des identifiants locaux, des redirections vérifiées et des mises de côté, sans réécrire les identifiants conservés ni les tags. Deux UUID différents restent deux groupes distincts ; les anciens sélecteurs qui ne sont pas des UUID gardent leur comparaison littérale.

Normalement, il liste les albums studio absents et laisse de côté singles, concerts, compilations/démos et vos exclusions. --all lève ces exclusions et la pagination, avec leur raison. C’est une comparaison de métadonnées, pas un gestionnaire d’achats, possession ou prêts ; identification d’édition et discographies incomplètes peuvent affecter le résultat.

--forget TITRE met une parution de côté sans effacer la source. --list montre ces décisions. --forget --remove TITRE la remet. Un groupe commun à plusieurs artistes constitue un seul choix de mise de côté ; la décision reste retrouvable par chacun des artistes cités dans les discographies conservées. Des groupes différents également correspondants sont refusés pour éviter de masquer le mauvais album. Cette comparaison utilise les discographies MusicBrainz ; --source est refusé au lieu d’être ignoré silencieusement.

`--remove` exige `--forget` ; `--list` et `--forget` ne peuvent pas être combinés. `--limit`, `--offset` et `--all` s’appliquent au rapport normal des albums manquants et sont refusés lors de la consultation ou modification des décisions de mise de côté.

La CLI liste, retire et applique uniquement les décisions du propriétaire `local`, y compris dans l’indication d’albums manquants des pages artiste. Les choix d’un autre compte restent privés et ne masquent aucun album dans ce rapport. Une sauvegarde complète de l’opérateur conserve toujours les données personnelles de tous les propriétaires.

## Syntaxe et arguments

```text
aede missing [name…]
```

Noms d’artistes/albums facultatifs ; la mise de côté exige une parution manquante non ambiguë.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--forget` | Retirer les données/décisions mémorisées dans cette portée. Aucun fichier audio n’est supprimé ni retagué. |
| `--list` | Lister les enregistrements ou décisions mémorisés au lieu du résumé/de l’opération habituelle. |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Inclure les parutions hors studio et mises de côté ainsi que toutes les lignes ; préciser leur exclusion habituelle. |
| `--remove` | Retirer la valeur personnelle désignée par cette commande ; sa portée est précisée ci-dessous. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede fetch --discography "Miles Davis"
aede missing "Miles Davis"
aede missing --forget "A missing album"
aede missing --list
aede missing --forget --remove "A missing album"
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[fetch](fetch.md), [artist](artist.md), [rules](rules.md).

Guide détaillé existant : [sources.md](../../sources.md).
