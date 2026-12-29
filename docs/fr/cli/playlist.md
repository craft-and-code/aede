# playlist — Créer des playlists

Les titres décochés de l’utilisateur local sont ignorés, comme dans les nouveaux exports `--m3u`. Si tous les titres d’un dossier demandé sont décochés, la génération est refusée avant écriture ; une ancienne liste n’est pas annoncée comme régénérée.

Pour des annotations exactes dupliquées et conservées, la première annotation Track de ce propriétaire détermine l’omission, comme les lectures privées et requêtes ordinaires. Un doublon masqué ultérieur ne remplace pas une première annotation visible. Les autres propriétaires et alias restent séparés ; aucune note ni preuve dupliquée n’est fusionnée ou supprimée. Les copies par lot suivent la même règle.

playlist écrit un .m3u portable dans chaque dossier d’album sélectionné. Les chemins sont relatifs à son dossier ; déplacer l’album et sa playlist conserve les liens. Une édition multi-disques reçoit une playlist au dossier d’album commun, disques dans l’ordre.

Sous macOS et Linux, une entrée contenant un chemin absolu Windows est refusée. La génération ajoute `./` aux noms relatifs qui commencent par `file:`, une barre oblique inverse ou un préfixe de lecteur comme `C:`. Un nom comme `C:track.flac` reste ainsi une entrée relative.

Sous Windows, une entrée comme `C:track.flac` est refusée car elle dépend du dossier courant de ce lecteur. Utilisez un chemin relatif à la playlist ou un chemin complet comme `C:\Music\track.flac`.

Dans le catalogue Windows, un chemin absolu ordinaire peut correspondre à un chemin canonique `\\?\` sur un lecteur ou un partage réseau. Les composants doivent garder la même graphie et désigner une seule piste.

Le schéma d’une URL doit se trouver au début de l’entrée. Un chemin absolu local peut contenir `://` après un nom de dossier. Un chemin comme `C://Music/track.flac` conserve son lecteur Windows. Dans le catalogue, les chemins Windows verbatim explicites contenant des barres obliques ou des composants `.` ou `..` sont refusés.

Par défaut, les lignes #EXTINF portent titre et durée. --simple garde seulement les chemins. --artists écrit aussi une discographie chronologique si les albums partagent un véritable dossier d’artiste. Les racines suivies et les dossiers d’albums catalogués sont écartés, y compris les dossiers d’albums d’autres artistes. --dry-run liste les destinations disponibles sans écrire et signale les dossiers absents et les destinations non ordinaires comme des échecs.

Une sélection de dossiers actualise une playlist de discographie uniquement si elle couvre toutes ses éditions, y compris celles d’autres artistes qui partagent la destination. Les éditions sans date, y compris les anciennes entrées dont l’année vaut `0`, suivent les éditions datées.

La commande crée/actualise des playlists annexes, pas des copies audio. Les droits des dossiers comptent. Pour exporter une sélection ailleurs, utiliser query --m3u --output ou collection --m3u. Pour lire le résultat, fournir son chemin M3U/M3U8 à play.

## Syntaxe et arguments

```text
aede playlist [folder…]
```

Dossiers musicaux catalogués facultatifs. Un fichier est refusé comme argument, y compris avec `--dry-run`.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--dry-run` | Afficher le travail prévu sans télécharger ni créer de résultats. Les outils et entrées peuvent être vérifiés. |
| `--simple` | Écrire les chemins de playlist sans les lignes de durée/titre #EXTINF. |
| `--playlist-scope album\|artist\|both` | Choisir les dossiers des albums, des artistes ou les deux. Par défaut : albums. `--artists` reste le raccourci historique pour les deux. Les autres M3U existants sont conservés. |
| `--artists` | Créer aussi une playlist par dossier d’artiste commun, lorsqu’il peut être identifié sans ambiguïté. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede playlist "$HOME/Music/Jazz" --dry-run
aede playlist "$HOME/Music/Jazz" --artists
```

## Résultat et erreurs

Un chemin contenant un caractère de contrôle autre qu’une tabulation littérale est refusé avant toute écriture. Les exports de sélection avec `--m3u` appliquent la même règle. Dans les playlists étendues, les caractères de contrôle non pris en charge dans les titres et les noms d’artistes sont remplacés par des espaces.

Lors de la résolution d’un M3U existant dans le catalogue, chaque entrée doit désigner une seule piste qui occupe son fichier entier. Un chemin vers un APE accompagné d’un CUE, une image de données ou une image SACD ne permet pas de désigner une piste à l’intérieur, même si le catalogue n’en liste qu’une seule pour ce fichier.

Le bilan distingue playlists prévues, écrites, à jour et échouées. --dry-run liste au plus les 20 premiers chemins prévus et compte la suite sans écrire ; les playlists identiques gardent leur date. Les éditions partageant un dossier contribuent à une playlist commune. La nouvelle playlist est écrite et synchronisée dans un fichier temporaire avant son remplacement. Si la synchronisation échoue, l’ancienne playlist reste en place. Aucun album catalogué sélectionné : message explicatif et réussite. Les erreurs de fichiers sont listées et comptées, et tout échec produit un code de sortie non nul. La playlist est du texte UTF-8 avec un nom .m3u ; aucun audio copié.

La vérification du contenu existant accepte uniquement un fichier ordinaire et compare ses octets avec un tampon de taille fixe, sans charger un fichier arbitraire en mémoire. Un lien ou fichier spécial à destination est refusé, plutôt que considéré comme à jour ou ouvert en attendant des données. Un dossier d’album ou d’artiste indisponible est signalé en échec et n’est pas recréé depuis le catalogue conservé ; les autres dossiers disponibles reçoivent leurs playlists. Les exports explicites de sélection peuvent toujours créer leur dossier de destination choisi.

Le nom généré reprend celui du dossier avec l’extension `.m3u`, dans la limite portable de 255 octets. Un nom trop long est raccourci sans couper de caractère UTF-8. La régénération conserve les permissions d’une playlist existante.

## Pour continuer

[play](play.md), [query](query.md), [collection](collection.md).

Guide détaillé existant : [playlists.md](../../playlists.md).
