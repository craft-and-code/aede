# countries — Explorer les origines

countries regroupe les artistes par pays/zone d’origine MusicBrainz avec comptes du catalogue. Il exige les preuves mémorisées, sans déduire l’origine d’un nom/fichier. Récupérer les métadonnées d’abord. Tris : name/title, albums, tracks, duration/length, size ; albums suit ici l’ordre du nombre d’artistes dans l’implémentation.

Un `--sort` explicite trie par ordre croissant ; ajouter `-` pour décroissant. Les égalités numériques conservent l’ordre alphabétique des pays dans les deux sens, avant pagination. Sans `--sort`, la liste garde son classement par nombre d’artistes décroissant.

Seules les identités d’artiste fiables contribuent une origine. Les listes humaines et les sélections `artists --country` sans résultat distinguent les rattachements non fiables des réponses fiables sans zone ; `aede review --all` montre les propositions en attente et les décisions conservées. Une identité refusée ou en attente ne signifie pas que MusicBrainz n’a fourni aucune zone. JSON/CSV contiennent uniquement les origines utilisables.

Si l’origine se résume à un code ISO, la liste affiche ce code comme nom. Les zones de même nom associées à des codes différents ont chacune leur ligne. Une origine qui indique seulement le nom rejoint la ligne avec code si ce nom est associé à un seul code connu. Si plusieurs pays partagent ce nom, l’origine garde une ligne distincte avec un code vide. Le nom complet peut sélectionner plusieurs lignes. Les initiales s’affichent uniquement si elles sélectionnent une seule ligne et ne reprennent aucun nom complet ni code ISO.

La liste des pays et les statistiques regroupent les noms de zones qui diffèrent seulement par la casse. Chaque ligne conserve la première graphie dans l’ordre du catalogue. Les codes ISO distincts continuent de distinguer les zones.

Une zone enregistrée dont le nom contient uniquement de la ponctuation reste sélectionnable par sa graphie exacte.

Un code pays nouvellement récupéré peut remplacer une zone absente s’il contient deux lettres ASCII. Un refus enregistré sur la référence actuelle de l’artiste masque aussi l’origine portée par une ancienne référence à la même identité MusicBrainz.

Cette commande de liste n’accepte pas de nom d’entité en argument. Ouvrir une entité via sa commande de détail, pas en ajoutant son nom à la liste. L’ordre est déterministe. Si disponible, --offset compte les lignes sautées depuis zéro, --limit est positif, --all est incompatible avec --limit. CSV/JSON exportent le résultat filtré/paginé, pas automatiquement toute la bibliothèque. Ajouter --all si disponible pour tout exporter. La liste reste en lecture seule.

## Syntaxe et arguments

```text
aede countries
```

Aucun argument positionnel. Employer les filtres ci-dessous.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--csv` | Produire un tableau CSV de ce résultat pour un tableur ; choisir un seul format de sortie. |
| `--output FILE / -o FILE` | Écrire l’export dans FICHIER plutôt que dans le terminal. Une sélection exige --csv, --json ou --m3u ; les exports propres à une commande suivent leurs règles. |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |
| `--json / -j` | Produire le résultat structuré JSON. Avec analyze, enregistrer des rapports plutôt que changer l’affichage du terminal. |
| `--separator ";" / --separator tab` | Uniquement avec --csv : virgule par défaut, un caractère comme ;, ou tab pour des tabulations. Entourer ; de guillemets dans le terminal. |
| `--sort ORDER` | Choisir une colonne disponible ; ajouter - pour décroître, par exemple duration-. Les valeurs de cette commande figurent ci-dessous. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede countries
aede artists --country "United Kingdom"
aede countries --json --output countries.json
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[artists](artists.md), [query](query.md).

Guide détaillé existant : [browsing.md](../../browsing.md).
