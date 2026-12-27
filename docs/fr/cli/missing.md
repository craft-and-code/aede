# missing — Repérer les albums manquants

missing compare les discographies MusicBrainz de confiance déjà récupérées à la collection locale. Lancer d’abord fetch --discography. Sans ces preuves, il explique que la comparaison est indisponible plutôt que prétendre la collection complète.

Un résultat vide concerne les discographies récupérées jusque-là, y compris si un filtre par artiste ou par album est appliqué.

L’identifiant de groupe de parutions dans les tags ou le graphe du catalogue suffit à reconnaître un album possédé, y compris une édition classée sous un autre artiste principal. Une identification MusicBrainz fiable rattachée à l’album local peut aussi fournir ce groupe. Un album local sans identité de groupe est rapproché par son titre seulement si celui-ci désigne un seul groupe dans la discographie de l’artiste. Les titres composés uniquement de signes de ponctuation gardent leur graphie littérale. L’artiste doit avoir un album local et une discographie fiable en cache. La réponse enregistrée sous la clé actuelle de l’artiste prime sur celle d’un ancien alias, même si elle est vide.

La casse d’un UUID ne change pas l’identité MusicBrainz. La comparaison reconnaît les variantes majuscules/minuscules des identifiants locaux, des redirections vérifiées et des mises de côté, sans réécrire les identifiants conservés ni les tags. Deux UUID différents restent deux groupes distincts ; les anciens sélecteurs qui ne sont pas des UUID gardent leur comparaison littérale.

Normalement, il liste les albums studio absents et laisse de côté singles, concerts, compilations/démos et vos exclusions. --all lève ces exclusions et la pagination, avec leur raison. C’est une comparaison de métadonnées, pas un gestionnaire d’achats, possession ou prêts ; identification d’édition et discographies incomplètes peuvent affecter le résultat.

--forget TITRE met une parution de côté sans effacer la source. --list montre ces décisions. --forget --remove TITRE la remet. Un groupe commun à plusieurs artistes constitue un seul choix de mise de côté ; la décision reste retrouvable par chacun des artistes cités dans les discographies conservées. Des groupes différents également correspondants sont refusés pour éviter de masquer le mauvais album. Cette comparaison utilise les discographies MusicBrainz ; --source est refusé au lieu d’être ignoré silencieusement.

Le filtre de cette liste examine le titre de l’album et chaque nom d’artiste crédité séparément. Les virgules ajoutées pour afficher la liste des artistes sont ignorées par la recherche.

Utilisez un UUID de groupe MusicBrainz avec `--forget`, `--list` ou `--forget --remove` pour sélectionner directement le groupe. Si le titre correspond à plusieurs groupes lors d’une modification, la commande affiche leurs identifiants et conserve les décisions. Le retrait d’une décision repose uniquement sur les données personnelles enregistrées et fonctionne même si le catalogue ou la discographie en cache est indisponible.

Un album studio manquant déjà mis de côté compte encore parmi les titres correspondants. Remettre ce même album de côté par son UUID conserve la décision existante. Une identité MusicBrainz d’artiste refusée ne peut pas fournir une discographie via une ancienne référence du catalogue qui désigne la même identité.

`--remove` exige `--forget` ; `--list` et `--forget` ne peuvent pas être combinés. `--limit`, `--offset` et `--all` s’appliquent au rapport normal des albums manquants et sont refusés lors de la consultation ou modification des décisions de mise de côté.

La CLI liste, retire et applique uniquement les décisions du propriétaire `local`, y compris dans l’indication d’albums manquants des pages artiste. Les choix d’un autre compte restent privés et ne masquent aucun album dans ce rapport. Une sauvegarde complète de l’opérateur conserve toujours les données personnelles de tous les propriétaires.

Les décisions enregistrées peuvent être listées avant le premier scan. Le nom des artistes provient du catalogue et des discographies disponibles. Le rapport des albums manquants et la liste des décisions sont indépendants des résultats d’analyse audio.

## Syntaxe et arguments

```text
aede missing [name…]
```

Noms d’artistes/albums facultatifs ; la mise de côté exige une parution manquante non ambiguë.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--forget` | Mettre de côté un album studio manquant par titre ou UUID de groupe. Avec `--remove`, retirer la décision enregistrée. |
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
