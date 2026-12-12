# genre — Explorer un genre

genre ouvre un genre local et ses albums/artistes. Il ne classe pas automatiquement l’audio. Les noms correspondent au catalogue ; genres montre les écritures présentes.

La section Albums conserve les éditions portant directement le genre, même si elles n’ont actuellement aucune piste locale. Les exports CSV/JSON/M3U contiennent uniquement les pistes réellement sélectionnées ; une édition vide n’ajoute aucune piste fictive.

Les sélections CSV/JSON/M3U suivent ce genre. La pagination affecte l’export ; --all convient à une playlist complète. Cette vue ne modifie aucun genre audio ; tag gère vos catégories personnelles, et les métadonnées originales restent sous le contrôle d’un outil de tags distinct.

## Syntaxe et arguments

```text
aede genre <name>
```

Un nom de genre catalogué.

Pour un nom composé uniquement de signes ou de ponctuation, saisir exactement le nom affiché par `aede genres`. Un `aede scan` ordinaire sépare les noms précédemment regroupés dans le catalogue.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--csv` | Produire un tableau CSV de ce résultat pour un tableur ; choisir un seul format de sortie. |
| `--m3u` | Produire une playlist M3U des pistes locales sélectionnées. Elle contient des chemins, pas une copie de la musique. |
| `--output FILE / -o FILE` | Écrire l’export dans FICHIER plutôt que dans le terminal. Une sélection exige --csv, --json ou --m3u ; les exports propres à une commande suivent leurs règles. |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |
| `--json / -j` | Produire le résultat structuré JSON. Avec analyze, enregistrer des rapports plutôt que changer l’affichage du terminal. |
| `--separator ";" / --separator tab` | Uniquement avec --csv : virgule par défaut, un caractère comme ;, ou tab pour des tabulations. Entourer ; de guillemets dans le terminal. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede genre Jazz
aede genre Jazz --all --m3u --output jazz.m3u8
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[genres](genres.md), [query](query.md).

Guide détaillé existant : [browsing.md](../../browsing.md).
