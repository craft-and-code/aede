# search — Chercher simplement

search retrouve les artistes, albums, pistes, enregistrements, œuvres, groupes de parution, labels et genres par texte libre. Les contributeurs et œuvres connus uniquement par les sources externes restent distincts des identités locales. Pour les correspondances par nom, la colonne Open propose une commande à copier pour ouvrir le résultat. Bash et Zsh acceptent aussi ces commandes quand le chemin contient une tabulation ou un saut de ligne.

La recherche retrouve un artiste par son nom principal ou par un de ses alias enregistrés. Chaque artiste apparaît une seule fois sous son nom dans le catalogue.

Un identifiant MusicBrainz exact retrouve aussi les entrées locales qui le portent. Les UUID sont comparés sans tenir compte de la casse. Les anciens identifiants opaques conservent leur orthographe. Les commandes proposées pour les résultats issus des sources conservent l’identifiant complet, même s’il commence par un tiret.

Commentaires, notes et paroles sont optionnels via --comments, --notes, --lyrics. Les paroles montrent les lignes trouvées plutôt que toute la chanson. --json garde l’origine found_in des textes. Il lit les informations mémorisées/annexes sans télécharger biographies ni paroles manquantes.

Les notes personnelles restent accessibles dans la recherche lorsque leur cible est absente du catalogue. En JSON, chaque résultat de note contient sa `reference` enregistrée et `id: null` si cette référence ne peut pas être résolue.

`--comments` parcourt tous les commentaires et affiche le premier qui correspond pour chaque piste. Pour une piste dans une image disque, la recherche utilise les commentaires du fichier audio sélectionné.

Une recherche composée uniquement de signes ou de ponctuation trouve les commentaires, notes, paroles et titres d’œuvres parentes issues des sources contenant exactement ces caractères. La recherche de texte ignore la casse et les accents.

Les exports CSV et M3U réunissent les pistes locales trouvées par leur nom, leur identifiant d’enregistrement, leurs commentaires, leurs paroles ou leurs notes personnelles, selon les options de recherche. Ils ne lisent pas le fichier des sources externes. Une note ajoute une ligne uniquement si elle désigne une piste présente dans le catalogue. Les exports retirent les doublons avant d’appliquer `--offset` et `--limit`. JSON et l’affichage humain paginent chaque catégorie de résultat séparément ; JSON garde les origines et respecte --output, y compris avec un tableau vide lorsqu’aucun résultat ne correspond. query convient aux intervalles, OU, exclusions et rôles relationnels.

## Syntaxe et arguments

```text
aede search <text>
```

Mots à chercher ; citer le texte composé.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--csv` | Produire un tableau CSV de ce résultat pour un tableur ; choisir un seul format de sortie. |
| `--m3u` | Produire une playlist M3U des pistes locales sélectionnées. Elle contient des chemins, pas une copie de la musique. |
| `--output FILE / -o FILE` | Écrire l’export dans FICHIER plutôt que dans le terminal. Une sélection exige --csv, --json ou --m3u ; les exports propres à une commande suivent leurs règles. |
| `--comments` | Chercher aussi dans les commentaires des fichiers ; désactivé par défaut. |
| `--notes` | Chercher aussi dans vos notes personnelles ; désactivé par défaut. |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |
| `--json / -j` | Produire le résultat structuré JSON. Avec analyze, enregistrer des rapports plutôt que changer l’affichage du terminal. |
| `--separator ";" / --separator tab` | Uniquement avec --csv : virgule par défaut, un caractère comme ;, ou tab pour des tabulations. Entourer ; de guillemets dans le terminal. |
| `--lyrics` | Avec track, afficher les paroles ; search, chercher leur texte ; fetch, télécharger les fichiers .lrc manquants depuis LRCLIB. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede search coltrane
aede search remaster --notes --comments
aede search train --lyrics
aede search coltrane --json --output search.json
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[query](query.md), [artist](artist.md), [track](track.md).

Guide détaillé existant : [querying.md](../../querying.md).
