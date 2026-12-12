# fingerprint — Calculer une empreinte acoustique

fingerprint décode l’audio local pour calculer une empreinte Chromaprint. Il n’interroge pas AcoustID ; fetch --identify le fait séparément, permettant de reprendre le réseau sans redécoder.

Sans portée, il cible les fichiers insuffisamment identifiés par titre/artiste, plutôt que décoder toute une bibliothèque déjà taguée. Un `TITLE` explicite non vide et un `ARTIST` ou son équivalent multivalué `ARTISTS` suffisent ; un artiste d’album ou un compositeur seul ne remplace pas l’artiste de la piste. Les chemins de fichiers ou dossiers catalogués sélectionnent explicitement ; --full inclut ceux identifiés/déjà calculés. --list montre les empreintes ; --dry-run prévoit sans décoder ni nécessiter l’outil.

Les entrées doivent désigner des fichiers locaux ordinaires avant le lancement de l’outil ; périphériques, tubes et adresses de protocole sont refusés. L’affichage des chemins et empreintes rend les caractères de contrôle du terminal littéralement ; les valeurs mémorisées et exportées conservent leur texte d’origine. Un aperçu ne crée ni fichier de sortie ni verrou d’écriture des données.

Aède requiert l’outil `fpcalc` de Chromaprint sur la machine qui l’héberge, dans le PATH ou dans une installation Homebrew standard sous macOS. Installez `chromaprint` avec Homebrew sous macOS ou `libchromaprint-tools` sous Debian/Ubuntu. L’outil fournit la durée même si elle manque au catalogue.

Aède lance `fpcalc -length 0` sur le fichier entier et conserve l’algorithme Chromaprint par défaut pour AcoustID.

Le fichier doit correspondre au dernier scan et rester stable pendant le calcul. S’il a changé, lancez `aede scan` avant de réessayer. Les empreintes calculées sont enregistrées dans `conclusions.json` sans republier le catalogue.

La liste des empreintes mémorisées ne prend pas non plus de verrou d’écriture et reste disponible pendant une collecte.

## Syntaxe et arguments

```text
aede fingerprint [folder…]
```

Restrictions facultatives par chemin de fichier ou dossier catalogué.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--list` | Lister les enregistrements ou décisions mémorisés au lieu du résumé/de l’opération habituelle. |
| `--full` | Calculer tous les fichiers sélectionnés, y compris identifiés et déjà calculés. |
| `--missing` | Calculer les empreintes manquantes des fichiers sélectionnés, y compris ceux déjà nommés ou identifiés. |
| `--dry-run` | Afficher le travail prévu sans télécharger ni créer de résultats. Les outils et entrées peuvent être vérifiés. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede fingerprint "$HOME/Music/Jazz" --dry-run
aede fingerprint "$HOME/Music/Jazz"
aede fingerprint --list
aede fetch --identify "$HOME/Music/Jazz"
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[fetch](fetch.md), [check](check.md).

Guide détaillé existant : [sources.md](../../sources.md).
