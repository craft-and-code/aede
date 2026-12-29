# album — Explorer un album

album ouvre une parution/édition locale avec pistes ordonnées, détails techniques, tags, crédits, annotations et déclarations externes attribuées séparément. Images et liens apportent le contexte ; ouvrir la page ne retague rien.

Le panneau des sources applique [les mêmes comparaisons que doctor](doctor.md) pour le type, le label et la date de l’édition.

Un identifiant MusicBrainz de parution distingue des éditions homonymes. Le groupe de parution relie l’identité d’album et les autres éditions locales. Les tags de groupement et de mouvement restent distincts des informations sourcées sur l’œuvre parente. Pour une piste à l’intérieur d’une image, le terminal utilise les tags du membre sélectionné. Un groupement peut apparaître seul. Les interprètes et les compositeurs restent distincts.

Le terminal affiche le numéro de catalogue même si l’édition n’a pas de label. Il ignore les valeurs vides lorsqu’il choisit les tags de groupement et de mouvement à afficher.

Un album daté peut afficher la composition du groupe à cette époque selon la source. Chaque musicien apparaît une seule fois, même si plusieurs périodes ou rôles se chevauchent. La page compte séparément les musiciens dont les dates ne permettent pas de les situer cette année-là. Un début ou une fin lisible permet d’exclure une année hors de la période, même si l’autre date est absente ou illisible. Cette composition décrit le groupe à l’époque de la parution, sans établir qui a joué sur l’album.

Les noms correspondent d’abord exactement après normalisation, puis par sous-chaîne lorsqu’aucun titre exact n’existe. Plusieurs éditions correspondantes sont montrées ensemble ; un identifiant MusicBrainz de parution limite le résultat à cette identité. --limit et --offset paginent les éditions, cinq par défaut, pour l’affichage comme pour les exports. CSV/JSON/M3U incluent toutes les pistes de ces éditions sélectionnées, sans seconde pagination des pistes. --all inclut toutes les éditions correspondantes. Continue ouvre enregistrements, artistes crédités et groupe.

Le terminal indique la plage d’éditions affichée lors de la pagination. Si le décalage dépasse les éditions correspondantes, il signale une page vide.

L’ordre des pistes rattache au disque 1 les pistes dont le numéro de disque est absent ou nul. Un disque suivant conserve son préfixe, par exemple `2-07`, même lorsqu’il est le seul disponible. Un scan ordinaire recalcule l’ordre des pistes pour les éditions existantes.

Les suggestions de doublons et d’autres éditions appliquent la même règle et comparent littéralement les titres d’albums ou de pistes formés uniquement de signes. Une édition vide ne suffit pas à établir un doublon. Les comparaisons d’encodage utilisent la fréquence exacte, même lorsque deux libellés de format affichent la même valeur arrondie.

Le bilan d’intégrité compte chaque fichier source une seule fois, même si plusieurs pistes proviennent de la même image. Pour chaque outil, le bilan utilise en priorité le rapport applicable le plus récent. Seul l’état importé `Match` indique une concordance MD5. Les analyses sans comparaison MD5 peuvent aussi figurer dans le bilan.

Les titres d’albums destinés au terminal affichent `📄` lorsqu’un PDF Digital Booklet adjacent est disponible, avec la même détection partagée que le serveur. La casse du nom est ignorée ; espaces, tirets et tirets bas sont admis. Les discographies, listes par facette et groupes d’éditions utilisent aussi cet indicateur. Un ajout ou retrait est visible sans rescanner ; cet indice n’ouvre pas le contenu du PDF. `[PDF?]` indique que la détection a dépassé un budget pris en charge. Les sorties JSON/CSV/M3U conservent les titres source sans décoration.

La détection ignore les entrées masquées, dont les fichiers compagnons de macOS. Elle applique les exclusions de fichiers même si la règle vise un alias du dossier.

## Syntaxe et arguments

```text
aede album <title|MusicBrainz release ID>
```

Un titre d’album ou identifiant MusicBrainz de parution exacte.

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
aede album "Kind of Blue"
aede album MUSICBRAINZ_RELEASE_ID
aede album "Kind of Blue" --all --m3u --output album.m3u8
```

Les valeurs ID en majuscules sont des exemples. Copier le vrai identifiant affiché ; ne pas saisir l’exemple ni des chevrons.

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[albums](albums.md), [release-group](release-group.md), [track](track.md).

Guide détaillé existant : [browsing.md](../../browsing.md).
