# extract — Extraire les images intégrées

extract écrit à côté de la musique les images déjà intégrées aux tags pris en charge. Il reste local, sans Cover Art Archive ni Fanart.tv. Le lancer avant fetch --covers si les fichiers contiennent une bonne pochette.

Par défaut, il extrait la pochette sélectionnée. --images conserve aussi dos/livrets/disques intégrés dans artwork/. --dry-run affiche le travail sans écrire ni créer le verrou d’écriture. Les images locales existantes ne sont pas remplacées. L’extraction regroupe une fois le catalogue par dossier et lit le premier fichier contenant des images dans chacun, en gardant l’ordre du catalogue : elle ne reparcourt pas toutes les pistes pour trouver cette source.

Pour un fichier audio placé directement à la racine d’un système de fichiers, l’image est extraite à cette racine. Dans un fichier Ogg FLAC, les images peuvent être contenues dans des blocs d’image FLAC ou dans des commentaires Vorbis `METADATA_BLOCK_PICTURE`.

Une image dont le nom commence par un point ne compte pas comme une pochette existante lors de l’extraction, comme lors d’un scan par défaut. Le fichier caché reste en place.

Il exige les droits d’écriture à côté de l’album mais lit seulement l’audio. Publier une nouvelle image exige un système de fichiers acceptant les liens physiques ; un système incompatible refuse la publication plutôt que risquer un remplacement. Les pixels JPEG et PNG statiques sont décodés avant publication, avec la même validation que [fetch](fetch.md) : fin du conteneur, 32 Mio en entrée, 8192 pixels par axe et 16 millions de pixels. Les images non décodables et les PNG animés sont refusés avant toute création de fichier. Aucun outil externe n’est nécessaire. Sans image intégrée, aucune image n’est produite ; une pochette peut ensuite être téléchargée. Rescanner pour actualiser le choix d’image du catalogue. artwork est un alias exact.

Alias : `aede artwork`. Options et comportement identiques.

Les sources audio doivent être des fichiers ordinaires, y compris les liens vers ces fichiers. Une FIFO ou un dossier est refusé avant ouverture. Si la signature et une extension reconnue indiquent des formats différents, la signature du conteneur prime. Cette vérification ne supprime pas les courses de remplacement concurrent du chemin.

## Syntaxe et arguments

```text
aede extract [folder…]
```

Dossiers de musique cataloguée facultatifs.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--images` | Garder les images annexes intégrées/téléchargées, par exemple dos et livrets, dans artwork/. |
| `--dry-run` | Afficher le travail prévu sans télécharger ni créer de résultats. Les outils et entrées peuvent être vérifiés. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede extract "$HOME/Music/Jazz" --dry-run
aede extract "$HOME/Music/Jazz" --images
```

## Résultat et erreurs

Dans l’aperçu --dry-run, les noms de dossiers sont affichés littéralement avant l’ajout des couleurs de présentation. Les séquences de contrôle d’un nom ne modifient pas le style de l’aperçu et ne disparaissent pas lorsque la couleur est désactivée.

Avec --images, chaque image annexe nouvellement créée est annoncée et comptée, y compris les écritures réussies avant ou après une image refusée dans le même dossier. Chaque refus est signalé séparément. Les images déjà présentes restent intactes et ne sont pas recomptées lors d’une relance. Les échecs par image figurent dans le bilan ; le lot terminé conserve son code de sortie de processus réussi habituel.

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[fetch](fetch.md), [scan](scan.md).

Guide détaillé existant : [library.md](../../library.md).
