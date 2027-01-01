# fingerprint — Calculer une empreinte acoustique

fingerprint décode l’audio local pour calculer une empreinte Chromaprint. Il n’interroge pas AcoustID ; fetch --identify le fait séparément, permettant de reprendre le réseau sans redécoder.

Par défaut, le calcul cible les fichiers insuffisamment identifiés. Un `TITLE` explicite non vide et un `ARTIST` ou son équivalent multivalué `ARTISTS` suffisent. Un UUID d’enregistrement MusicBrainz valide identifie aussi le fichier. Un identifiant malformé reste conservé et la sélection par défaut vérifie encore le titre et l’artiste de la piste. Les chemins de fichiers ou dossiers catalogués permettent de cibler une sélection. `--full` inclut les fichiers déjà identifiés et les empreintes déjà calculées. `--dry-run` présente le travail prévu sans décoder ni nécessiter l’outil.

Les entrées doivent désigner des fichiers locaux ordinaires avant le lancement de l’outil ; périphériques, tubes et adresses de protocole sont refusés. L’affichage des chemins et empreintes rend les caractères de contrôle du terminal littéralement ; les valeurs mémorisées et exportées conservent leur texte d’origine. Un aperçu ne crée ni fichier de sortie ni verrou d’écriture des données.

Aède requiert l’outil `fpcalc` de Chromaprint sur la machine qui l’héberge, dans le PATH ou dans une installation Homebrew standard sous macOS. Installez `chromaprint` avec Homebrew sous macOS ou `libchromaprint-tools` sous Debian/Ubuntu. L’outil fournit la durée même si elle manque au catalogue.

Aède lance `fpcalc -length 0` sur le fichier entier et conserve l’algorithme Chromaprint par défaut pour AcoustID.

Le fichier doit correspondre au dernier scan et rester stable pendant le calcul. Avant de sauvegarder un lot, Aède vérifie de nouveau chaque fichier mesuré et conserve les empreintes des fichiers restés stables. Si un fichier a changé, lancez `aede scan` avant de réessayer. Les empreintes sont enregistrées dans `conclusions.json` sans republier le catalogue.

Une empreinte mémorisée composée uniquement de caractères d’espacement est considérée comme manquante à la lecture du catalogue ou des conclusions. La lecture laisse les anciens fichiers intacts. Lancez `aede fingerprint --missing` pour calculer les empreintes manquantes en conservant celles déjà enregistrées.

`--list` affiche les empreintes mémorisées sans verrou d’écriture, y compris pendant une collecte. Cette option est incompatible avec `--full`, `--missing` et `--dry-run`. Les filtres par nom s’appliquent au titre, au chemin et à chaque valeur de `ARTIST` ou `ARTISTS`, dans la liste comme pendant le calcul.

## Syntaxe et arguments

```text
aede fingerprint [--list | [--missing | --full] [--dry-run]] [path…] [name…]
```

Les chemins existants limitent la sélection aux fichiers ou dossiers catalogués. Parmi ces fichiers, il suffit qu’un des noms fournis corresponde. Pour exiger un dossier, précisez son chemin, par exemple `./Jazz`. Aède refuse un chemin absent qui contient un séparateur de répertoires ou se termine par une extension audio.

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
aede fingerprint --list "$HOME/Music/Jazz" "Miles Davis"
aede fingerprint "$HOME/Music/Jazz"
aede fingerprint --list
aede fetch --identify "$HOME/Music/Jazz"
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[fetch](fetch.md), [check](check.md).

Guide détaillé existant : [sources.md](../../sources.md).
